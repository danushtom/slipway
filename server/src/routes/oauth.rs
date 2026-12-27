//! Lets people connect AI apps to their account, with OAuth 2.1. An app says who it is, the
//! person says yes in the browser, and the app gets a token that only the MCP server takes.
//! Such a token lasts an hour. The app renews it with a second one, which works once.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use axum::{
    Form, Json, Router,
    extract::State,
    http::{Extensions, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64URL};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{DateTime, doc, oid::ObjectId, to_document},
    options::ReturnDocument,
};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Body, Path, iso, object_id};
use crate::{
    AppState,
    ai::door::Via,
    auth::{Acting, SessionUser, digest, new_token},
    db::{APP_CLIENTS, CONNECTION_TOKENS, CONNECTIONS, Op},
    error::{ApiError, ApiResult, bad},
    hooks::check_url,
    limiter::source,
    models::{AppClient, AppCode, Connection, ConnectionToken},
};

/// Tells these tokens from access tokens, which people make themselves.
pub const TOKEN_PREFIX: &str = "slipmcp_";
const MINUTE: i64 = 60 * 1000;
const CODE_LASTS: i64 = 5 * MINUTE;
const TOKEN_LASTS: i64 = 60 * MINUTE;
const RENEWAL_LASTS: i64 = 90 * 24 * 60 * MINUTE;
/// An app may ask again when an answer got lost on the way. Later than this, somebody else
/// has the token too.
const SECOND_CHANCE: i64 = MINUTE;
/// How long an app stays known that announced itself and was never connected.
const CLIENT_LASTS: i64 = 24 * 60 * MINUTE;
const MAX_CONNECTIONS: u64 = 50;
const REGISTRATIONS_PER_SOURCE: u32 = 30;
const TOKENS_PER_SOURCE: u32 = 600;
const MAX_REDIRECTS: usize = 50;

fn in_future(ms: i64) -> DateTime {
    DateTime::from_millis(DateTime::now().timestamp_millis() + ms)
}

/// The address of the MCP server, which is what the tokens are for.
fn resource(state: &AppState) -> String {
    format!("{}/mcp", state.mail.base)
}

// ---- What the server says about itself ----

pub fn well_known() -> Router<AppState> {
    Router::new()
        .route("/oauth-protected-resource", get(about_resource))
        .route("/oauth-protected-resource/mcp", get(about_resource))
        .route("/oauth-authorization-server", get(about_server))
        // Anything else must not get the page that the web interface starts with.
        .fallback(async || ApiError::NotFound("There is nothing here."))
}

/// Web pages may read these too. There is nothing secret in them.
fn public(about: Value) -> Response {
    ([(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")], Json(about)).into_response()
}

async fn about_resource(State(state): State<AppState>) -> Response {
    public(json!({
        "resource": resource(&state),
        "authorization_servers": [state.mail.base],
        "scopes_supported": ["read", "write"],
        "bearer_methods_supported": ["header"],
        "resource_name": "Slipway",
    }))
}

async fn about_server(State(state): State<AppState>) -> Response {
    let base = &state.mail.base;
    public(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/connect"),
        "token_endpoint": format!("{base}/api/oauth/token"),
        "registration_endpoint": format!("{base}/api/oauth/register"),
        "revocation_endpoint": format!("{base}/api/oauth/revoke"),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": ["read", "write", "offline_access"],
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true,
    }))
}

// ---- Which app it is ----

/// What an app says about itself, here or at an address of its own.
#[derive(Clone, Deserialize)]
pub struct AboutApp {
    client_id: Option<String>,
    client_name: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
}

/// Whether an app may be sent back to an address: on the web, on the person's own computer,
/// or with a scheme that belongs to an app.
fn check_redirect(uri: &str) -> ApiResult<Url> {
    let wrong = || bad("The app wants to be sent back to an address that is not allowed.");
    let url = Url::parse(uri).map_err(|_| wrong())?;
    let apps = ["cursor", "vscode", "vscode-insiders", "windsurf", "claude"];
    let fits = match url.scheme() {
        "https" => url.host_str().is_some(),
        "http" => is_own_computer(&url),
        scheme => apps.contains(&scheme) || scheme.contains('.'),
    };
    let plain = url.fragment().is_none() && url.username().is_empty() && url.password().is_none();
    if !fits || !plain || uri.len() > 1000 {
        return Err(wrong());
    }
    Ok(url)
}

fn is_own_computer(url: &Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// Whether an address is one of those the app named. On the person's own computer the port
/// can differ, since an app takes one that is free.
fn is_registered(known: &[String], uri: &str) -> bool {
    if known.iter().any(|known| known == uri) {
        return true;
    }
    let same_but_port = |known: &str| {
        let (Ok(mut known), Ok(mut uri)) = (Url::parse(known), Url::parse(uri)) else {
            return false;
        };
        let local = known.scheme() == "http" && is_own_computer(&known);
        local && known.set_port(None).is_ok() && uri.set_port(None).is_ok() && known == uri
    };
    known.iter().any(|known| same_but_port(known))
}

/// Apps that describe themselves at an address, kept for a while.
static DESCRIBED: LazyLock<Mutex<HashMap<String, (Instant, AppClient)>>> =
    LazyLock::new(Mutex::default);
const KEEP_DESCRIPTION: Duration = Duration::from_secs(10 * 60);
const MAX_DESCRIPTION: usize = 64 * 1024;

async fn described(state: &AppState, id: &str) -> ApiResult<AppClient> {
    let unclear = || bad("The app does not say properly who it is, so it can't be connected.");
    let lock = || DESCRIBED.lock().unwrap_or_else(PoisonError::into_inner);
    let known = lock()
        .get(id)
        .filter(|(at, _)| at.elapsed() < KEEP_DESCRIPTION)
        .cloned();
    if let Some((_, app)) = known {
        return Ok(app);
    }
    // The address comes from outside, so it must not lead into the server's own network.
    let url = Url::parse(&check_url(id, state.private_hooks)?).map_err(|_| unclear())?;
    let secure = url.scheme() == "https" || state.private_hooks;
    if !secure || url.path() == "/" || url.fragment().is_some() || url.as_str() != id {
        return Err(unclear());
    }
    let unreachable = |error: reqwest::Error| {
        tracing::warn!(%error, "an app's description can't be read");
        bad("The app says who it is at an address that can't be reached from this server.")
    };
    let answer = state.web.get(url).timeout(Duration::from_secs(8));
    let answer = answer
        .header(header::ACCEPT, "application/json")
        .send()
        .await;
    let mut answer = answer.map_err(unreachable)?;
    if answer.status() != StatusCode::OK {
        return Err(unclear());
    }
    let mut text = Vec::new();
    while let Some(part) = answer.chunk().await.map_err(unreachable)? {
        text.extend_from_slice(&part);
        if text.len() > MAX_DESCRIPTION {
            return Err(unclear());
        }
    }
    let about: AboutApp = serde_json::from_slice(&text).map_err(|_| unclear())?;
    if about.client_id.as_deref() != Some(id) {
        return Err(unclear());
    }
    let app = AppClient {
        id: id.to_owned(),
        ..client(about)?
    };
    let mut all = lock();
    if all.len() > 200 {
        all.retain(|_, (at, _)| at.elapsed() < KEEP_DESCRIPTION);
    }
    all.insert(id.to_owned(), (Instant::now(), app.clone()));
    Ok(app)
}

/// A new app from what it says about itself.
fn client(about: AboutApp) -> ApiResult<AppClient> {
    if about.redirect_uris.is_empty() || about.redirect_uris.len() > MAX_REDIRECTS {
        return Err(bad(
            "An app has to name the addresses it can be sent back to.",
        ));
    }
    for uri in &about.redirect_uris {
        check_redirect(uri)?;
    }
    let name: String = about.client_name.unwrap_or_default();
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    Ok(AppClient {
        id: new_token(),
        name: if name.is_empty() {
            "An app".into()
        } else {
            name
        },
        redirect_uris: about.redirect_uris,
        created_at: DateTime::now(),
        expires_at: Some(in_future(CLIENT_LASTS)),
    })
}

async fn find_client(state: &AppState, id: &str) -> ApiResult<AppClient> {
    if id.contains("://") {
        return described(state, id).await;
    }
    let found = state.db.app_clients().find_one(doc! { "_id": id }).await?;
    found.ok_or_else(|| bad("This server does not know the app any more. Connect it again."))
}

/// What goes wrong between an app and this server, in the words of OAuth.
pub struct Refusal(StatusCode, &'static str, String);

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let Self(status, error, description) = self;
        let body = json!({ "error": error, "error_description": description });
        (status, Json(body)).into_response()
    }
}

fn refuse(error: &'static str, description: &str) -> Refusal {
    Refusal(StatusCode::BAD_REQUEST, error, description.into())
}

impl From<ApiError> for Refusal {
    fn from(error: ApiError) -> Self {
        match error {
            ApiError::BadRequest(reason) => refuse("invalid_request", &reason),
            ApiError::TooManyAttempts => Self(
                StatusCode::TOO_MANY_REQUESTS,
                "temporarily_unavailable",
                "Too many attempts. Try again later.".into(),
            ),
            other => {
                tracing::error!(?other, "connecting an app failed");
                Self(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "server_error",
                    "Something went wrong on the server.".into(),
                )
            }
        }
    }
}

impl From<mongodb::error::Error> for Refusal {
    fn from(error: mongodb::error::Error) -> Self {
        ApiError::from(error).into()
    }
}

/// Apps announce themselves here when they have no address that says who they are.
pub async fn register(
    State(state): State<AppState>,
    extensions: Extensions,
    Body(about): Body<AboutApp>,
) -> Result<Response, Refusal> {
    let from = format!("register {}", source(&extensions));
    state.limiter.hit(&from, REGISTRATIONS_PER_SOURCE)?;
    let client = client(about).map_err(|error| match error {
        ApiError::BadRequest(reason) => refuse("invalid_redirect_uri", &reason),
        other => other.into(),
    })?;
    state.db.app_clients().insert_one(&client).await?;
    let about = json!({
        "client_id": client.id,
        "client_id_issued_at": client.created_at.timestamp_millis() / 1000,
        "client_name": client.name,
        "redirect_uris": client.redirect_uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    Ok((StatusCode::CREATED, Json(about)).into_response())
}

// ---- The person decides ----

/// What the app asks for, from the address that it sent the person to.
#[derive(Deserialize)]
pub struct Request {
    client_id: String,
    redirect_uri: String,
    #[serde(default)]
    response_type: String,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: String,
    scope: Option<String>,
    state: Option<String>,
    resource: Option<String>,
}

#[derive(Serialize)]
pub struct Question {
    app: String,
    /// Where the person is sent afterwards, so that they can see whether that fits.
    goes_to: String,
    /// Whether that is a program on their own computer, which can call itself anything.
    own_computer: bool,
    /// Whether the app wants to change things too.
    wants_write: bool,
}

fn wants_write(scope: Option<&str>) -> bool {
    scope.is_none_or(|scope| scope.split(' ').any(|word| word == "write"))
}

async fn check(state: &AppState, ask: &Request) -> ApiResult<(AppClient, Url)> {
    let app = find_client(state, &ask.client_id).await?;
    let url = check_redirect(&ask.redirect_uri)?;
    if !is_registered(&app.redirect_uris, &ask.redirect_uri) {
        return Err(bad(
            "The app wants to be sent back to an address it did not name before.",
        ));
    }
    let challenge = &ask.code_challenge;
    let is_hash = challenge.len() == 43
        && challenge
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ask.response_type != "code" || ask.code_challenge_method != "S256" || !is_hash {
        return Err(bad(
            "The app does not ask in a way that is safe. It may be too old.",
        ));
    }
    if !is_for_us(state, ask.resource.as_deref()) {
        return Err(bad("The app wants to use another server than this one."));
    }
    Ok((app, url))
}

fn is_for_us(state: &AppState, wanted: Option<&str>) -> bool {
    wanted.is_none_or(|wanted| {
        let wanted = wanted.trim_end_matches('/');
        wanted == resource(state) || wanted == state.mail.base
    })
}

/// What to ask the person.
pub async fn ask(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
    Body(ask): Body<Request>,
) -> ApiResult<Json<Question>> {
    state.limiter.hit(&format!("connect {}", user.id), 100)?;
    let (app, url) = check(&state, &ask).await?;
    let own_computer = url.scheme() == "http";
    Ok(Json(Question {
        app: app.name,
        goes_to: match url.scheme() {
            "http" | "https" => url.host_str().unwrap_or_default().to_owned(),
            scheme => format!("{scheme}:"),
        },
        own_computer,
        wants_write: wants_write(ask.scope.as_deref()),
    }))
}

#[derive(Deserialize)]
pub struct Decision {
    request: Request,
    allow: bool,
    can_write: bool,
}

#[derive(Serialize)]
pub struct Onward {
    /// Where the browser goes next.
    to: String,
}

pub async fn decide(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
    Body(decision): Body<Decision>,
) -> ApiResult<Json<Onward>> {
    state.limiter.hit(&format!("connect {}", user.id), 100)?;
    let ask = decision.request;
    let (app, mut url) = check(&state, &ask).await?;
    if decision.allow {
        let mine = doc! { "user_id": user.id };
        if state.db.connections().count_documents(mine).await? >= MAX_CONNECTIONS {
            return Err(bad(format!(
                "You can connect at most {MAX_CONNECTIONS} apps. Disconnect one first."
            )));
        }
        let code = new_token();
        let stored = AppCode {
            id: digest(&code),
            user_id: user.id,
            client_id: ask.client_id.clone(),
            client_name: app.name,
            redirect_uri: ask.redirect_uri,
            challenge: ask.code_challenge,
            can_write: decision.can_write && wants_write(ask.scope.as_deref()),
            connection_id: ObjectId::new(),
            used: false,
            expires_at: in_future(CODE_LASTS),
        };
        state.db.app_codes().insert_one(&stored).await?;
        url.query_pairs_mut().append_pair("code", &code);
    } else {
        url.query_pairs_mut().append_pair("error", "access_denied");
    }
    if let Some(theirs) = &ask.state {
        url.query_pairs_mut().append_pair("state", theirs);
    }
    // Lets the app notice when an answer is not from the server it asked.
    url.query_pairs_mut().append_pair("iss", &state.mail.base);
    Ok(Json(Onward { to: url.into() }))
}

// ---- Tokens ----

#[derive(Deserialize)]
pub struct TokenRequest {
    grant_type: String,
    client_id: Option<String>,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    resource: Option<String>,
}

#[derive(Serialize)]
pub struct Tokens {
    access_token: String,
    token_type: &'static str,
    expires_in: i64,
    refresh_token: String,
    scope: &'static str,
}

const GONE: &str = "This is not valid any more. Connect again.";

/// Makes the two tokens of a connection, and what to write for them.
fn issue(connection: &Connection) -> ApiResult<(Tokens, Vec<Op>)> {
    let token = |renews: bool, lasts: i64| -> ApiResult<(String, Op)> {
        let token = format!("{TOKEN_PREFIX}{}", new_token());
        let stored = ConnectionToken {
            id: digest(&token),
            connection_id: connection.id,
            renews,
            used_at: None,
            expires_at: in_future(lasts),
        };
        Ok((token, Op::Insert(CONNECTION_TOKENS, to_document(&stored)?)))
    };
    let (access_token, first) = token(false, TOKEN_LASTS)?;
    let (refresh_token, second) = token(true, RENEWAL_LASTS)?;
    let tokens = Tokens {
        access_token,
        token_type: "Bearer",
        expires_in: TOKEN_LASTS / 1000,
        refresh_token,
        scope: if connection.can_write {
            "read write"
        } else {
            "read"
        },
    };
    Ok((tokens, vec![first, second]))
}

/// Ends a connection, with all its tokens.
fn end(connection_id: ObjectId) -> [Op; 2] {
    [
        Op::DeleteMany(CONNECTIONS, doc! { "_id": connection_id }),
        Op::DeleteMany(CONNECTION_TOKENS, doc! { "connection_id": connection_id }),
    ]
}

pub async fn token(
    State(state): State<AppState>,
    extensions: Extensions,
    Form(ask): Form<TokenRequest>,
) -> Result<Json<Tokens>, Refusal> {
    let from = format!("connect {}", source(&extensions));
    state.limiter.hit(&from, TOKENS_PER_SOURCE)?;
    if !is_for_us(&state, ask.resource.as_deref()) {
        return Err(refuse(
            "invalid_target",
            "Tokens from here are only for this server.",
        ));
    }
    match ask.grant_type.as_str() {
        "authorization_code" => first_tokens(&state, ask).await,
        "refresh_token" => renew(&state, ask).await,
        _ => Err(refuse(
            "unsupported_grant_type",
            "Use a code or a refresh token.",
        )),
    }
}

async fn first_tokens(state: &AppState, ask: TokenRequest) -> Result<Json<Tokens>, Refusal> {
    let db = &state.db;
    let code = ask.code.unwrap_or_default();
    // Used up in the same step as it is read, so two requests can't both have it.
    let this = doc! { "_id": digest(&code), "expires_at": { "$gt": DateTime::now() } };
    let used = doc! { "$set": { "used": true } };
    let found = db
        .app_codes()
        .find_one_and_update(this, used)
        .return_document(ReturnDocument::Before)
        .await?;
    let code = found.ok_or_else(|| refuse("invalid_grant", GONE))?;
    if code.used {
        // Somebody else has it too, so what was given out for it is not safe either.
        db.write_all(&end(code.connection_id)).await?;
        return Err(refuse("invalid_grant", GONE));
    }
    let verifier = ask.code_verifier.unwrap_or_default();
    let proven = (43..=128).contains(&verifier.len())
        && BASE64URL.encode(Sha256::digest(&verifier)) == code.challenge;
    let same = ask.client_id.as_deref() == Some(&code.client_id)
        && ask
            .redirect_uri
            .as_deref()
            .is_none_or(|uri| uri == code.redirect_uri);
    if !proven || !same {
        return Err(refuse("invalid_grant", "This code is for another app."));
    }
    let now = DateTime::now();
    let connection = Connection {
        id: code.connection_id,
        user_id: code.user_id,
        client_id: code.client_id,
        name: code.client_name,
        can_write: code.can_write,
        created_at: now,
        last_used_at: None,
        expires_at: in_future(RENEWAL_LASTS),
    };
    let (tokens, mut ops) = issue(&connection)?;
    ops.push(Op::Insert(
        CONNECTIONS,
        to_document(&connection).map_err(ApiError::from)?,
    ));
    // It is in use now, so it stays known.
    ops.push(Op::UpdateMany(
        APP_CLIENTS,
        doc! { "_id": &connection.client_id },
        doc! { "$unset": { "expires_at": "" } },
    ));
    db.write_all(&ops).await?;
    Ok(Json(tokens))
}

async fn renew(state: &AppState, ask: TokenRequest) -> Result<Json<Tokens>, Refusal> {
    let db = &state.db;
    let gone = || refuse("invalid_grant", GONE);
    let now = DateTime::now();
    let token = digest(&ask.refresh_token.unwrap_or_default());
    let this = doc! { "_id": &token, "renews": true, "expires_at": { "$gt": now } };
    let old = db
        .connection_tokens()
        .find_one(this)
        .await?
        .ok_or_else(gone)?;
    let connection = doc! { "_id": old.connection_id };
    let connection = db
        .connections()
        .find_one(connection)
        .await?
        .ok_or_else(gone)?;
    if ask.client_id.is_some_and(|id| id != connection.client_id) {
        return Err(gone());
    }
    let long_used = |at: DateTime| at.timestamp_millis() < now.timestamp_millis() - SECOND_CHANCE;
    if old.used_at.is_some_and(long_used) {
        // The app has a newer one by now, so this comes from someone who copied it.
        db.write_all(&end(connection.id)).await?;
        return Err(gone());
    }
    let (tokens, mut ops) = issue(&connection)?;
    if old.used_at.is_none() {
        ops.push(Op::UpdateMany(
            CONNECTION_TOKENS,
            doc! { "_id": &token, "used_at": null },
            doc! { "$set": { "used_at": now } },
        ));
    }
    // Fails if the person disconnected the app at this very moment.
    ops.push(Op::UpdateOne(
        CONNECTIONS,
        doc! { "_id": connection.id },
        doc! { "$set": { "expires_at": in_future(RENEWAL_LASTS) } },
    ));
    db.write_all(&ops).await?;
    Ok(Json(tokens))
}

#[derive(Deserialize)]
pub struct Revocation {
    token: String,
}

/// Lets an app disconnect itself.
pub async fn revoke(
    State(state): State<AppState>,
    extensions: Extensions,
    Form(ask): Form<Revocation>,
) -> Result<StatusCode, Refusal> {
    let from = format!("connect {}", source(&extensions));
    state.limiter.hit(&from, TOKENS_PER_SOURCE)?;
    let this = doc! { "_id": digest(&ask.token) };
    if let Some(token) = state.db.connection_tokens().find_one(this).await? {
        state.db.write_all(&end(token.connection_id)).await?;
    }
    Ok(StatusCode::OK)
}

/// Whom an app acts for, by the token it got.
pub async fn acting(state: &AppState, token: &str) -> ApiResult<Acting> {
    const WRONG: ApiError = ApiError::Unauthorized("This connection is not valid any more.");
    let (db, now) = (&state.db, DateTime::now());
    let this = doc! { "_id": digest(token), "renews": false, "expires_at": { "$gt": now } };
    let token = db.connection_tokens().find_one(this).await?.ok_or(WRONG)?;
    let connection = doc! { "_id": token.connection_id };
    let connection = db.connections().find_one(connection).await?.ok_or(WRONG)?;
    // Once a minute is precise enough.
    let is_old = |at: DateTime| at.timestamp_millis() < now.timestamp_millis() - MINUTE;
    if connection.last_used_at.is_none_or(is_old) {
        let used = doc! { "$set": { "last_used_at": now } };
        db.connections()
            .update_one(doc! { "_id": connection.id }, used)
            .await?;
    }
    let user = db
        .users()
        .find_one(doc! { "_id": connection.user_id })
        .await?;
    Ok(Acting::new(
        user.ok_or(WRONG)?,
        Via::App,
        connection.can_write,
    ))
}

// ---- What is connected ----

#[derive(Serialize)]
pub struct ConnectionView {
    id: String,
    name: String,
    can_write: bool,
    created_at: String,
    last_used_at: Option<String>,
}

pub async fn list(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
) -> ApiResult<Json<Vec<ConnectionView>>> {
    let (mine, newest) = (doc! { "user_id": user.id }, doc! { "_id": -1 });
    let found = state.db.connections().find(mine).sort(newest).await?;
    let found: Vec<Connection> = found.try_collect().await?;
    let view = |c: Connection| ConnectionView {
        id: c.id.to_hex(),
        name: c.name,
        can_write: c.can_write,
        created_at: iso(c.created_at),
        last_used_at: c.last_used_at.map(iso),
    };
    Ok(Json(found.into_iter().map(view).collect()))
}

pub async fn remove(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let this = doc! { "_id": object_id(&id, "Connection")?, "user_id": user.id };
    if let Some(connection) = state.db.connections().find_one(this).await? {
        state.db.write_all(&end(connection.id)).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_are_only_sent_back_where_they_belong() {
        for fine in [
            "https://claude.ai/api/mcp/auth_callback",
            "http://localhost:3118/callback",
            "http://127.0.0.1/callback",
            "http://[::1]:80/x",
            "cursor://anysphere.cursor-retrieval/oauth/callback",
            "com.example.app:/done",
        ] {
            assert!(check_redirect(fine).is_ok(), "{fine}");
        }
        for wrong in [
            "http://example.com/callback",
            "javascript:alert(1)",
            "data:text/html,x",
            "file:///c:/x",
            "https://user@example.com/",
            "https://example.com/#x",
            "http://localhost.example.com/",
            "/callback",
        ] {
            assert!(check_redirect(wrong).is_err(), "{wrong}");
        }
        let known = [
            "http://localhost/callback".into(),
            "https://a.example/x".into(),
        ];
        let fits = |uri| is_registered(&known, uri);
        assert!(fits("http://localhost:41234/callback") && fits("https://a.example/x"));
        for other in [
            "http://localhost:41234/other",
            "http://127.0.0.1:41234/callback",
            "https://a.example:8443/x",
            "https://localhost/callback",
            "http://localhost/callback?x=1",
        ] {
            assert!(!fits(other), "{other}");
        }
    }
}
