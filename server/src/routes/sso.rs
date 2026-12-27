//! Signing in through another service, such as Google, Microsoft or a company's own, with
//! OpenID Connect.

use axum::{
    extract::State,
    http::{
        HeaderMap, StatusCode,
        header::{COOKIE, LOCATION, SET_COOKIE},
    },
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64URL};
use mongodb::bson::{DateTime, doc, oid::ObjectId};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{Query, accounts::may_sign_up};
use crate::{
    AppState,
    auth::{digest, new_token, start_session},
    db::{CONNECTIONS, Op, SESSIONS, TOKENS, USERS},
    error::{ApiError, ApiResult, bad},
    models::{SsoState, User},
};

const COOKIE_NAME: &str = "slipway_sso";
const TEN_MINUTES: i64 = 10 * 60;

/// Where the service can be reached, as it says itself.
#[derive(Clone, Deserialize)]
pub struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
}

#[derive(Deserialize)]
struct Tokens {
    id_token: String,
}

/// What the service says about a person.
#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: Audience,
    exp: i64,
    nonce: Option<String>,
    sub: String,
    email: Option<String>,
    #[serde(default)]
    email_verified: Option<serde_json::Value>,
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

fn outside(error: reqwest::Error) -> ApiError {
    ApiError::Internal(format!("single sign-on: {error}"))
}

async fn discover(state: &AppState) -> ApiResult<Discovery> {
    let sso = state
        .sso
        .as_ref()
        .ok_or(ApiError::NotFound("Single sign-on is not set up."))?;
    let found = sso.discovery.get_or_try_init(|| async {
        let url = format!(
            "{}/.well-known/openid-configuration",
            sso.issuer.trim_end_matches('/')
        );
        let response = state.sso_client.get(url).send().await.map_err(outside)?;
        response
            .error_for_status()
            .map_err(outside)?
            .json::<Discovery>()
            .await
            .map_err(outside)
    });
    Ok(found.await?.clone())
}

fn redirect_uri(state: &AppState) -> String {
    format!("{}/api/auth/sso/callback", state.mail.base)
}

fn go(to: &str, cookies: &[String]) -> Response {
    let mut response = (StatusCode::SEE_OTHER, [(LOCATION, to.to_owned())]).into_response();
    for cookie in cookies {
        if let Ok(cookie) = cookie.parse() {
            response.headers_mut().append(SET_COOKIE, cookie);
        }
    }
    response
}

fn cookie(state: &AppState, value: &str, age: i64) -> String {
    let secure = if state.secure_cookie { "; Secure" } else { "" };
    format!(
        "{COOKIE_NAME}={value}; Path=/api/auth/sso; HttpOnly; SameSite=Lax; Max-Age={age}{secure}"
    )
}

#[derive(Deserialize)]
pub struct Start {
    #[serde(default)]
    next: String,
}

pub async fn start(
    State(state): State<AppState>,
    Query(start): Query<Start>,
) -> ApiResult<Response> {
    let service = discover(&state).await?;
    let sso = state
        .sso
        .as_ref()
        .ok_or(ApiError::NotFound("Single sign-on is not set up."))?;
    let (secret, verifier, nonce) = (new_token(), new_token(), new_token());
    // Only ever to a page of this server.
    let next = start.next;
    let next = if next.starts_with('/') && !next.starts_with("//") && !next.contains('\\') {
        next
    } else {
        "/".into()
    };
    let expires = DateTime::now().timestamp_millis() + TEN_MINUTES * 1000;
    state
        .db
        .sso_states()
        .insert_one(SsoState {
            id: digest(&secret),
            verifier: verifier.clone(),
            nonce: nonce.clone(),
            next,
            expires_at: DateTime::from_millis(expires),
        })
        .await?;
    let challenge = BASE64URL.encode(Sha256::digest(&verifier));
    let mut url = reqwest::Url::parse(&service.authorization_endpoint)
        .map_err(|e| ApiError::Internal(format!("single sign-on: {e}")))?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("scope", "openid email profile")
        .append_pair("client_id", &sso.client_id)
        .append_pair("redirect_uri", &redirect_uri(&state))
        .append_pair("state", &secret)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    // The cookie ties the way back to this browser, so nobody can be made to finish a sign-in
    // that someone else began.
    Ok(go(url.as_str(), &[cookie(&state, &secret, TEN_MINUTES)]))
}

#[derive(Deserialize)]
pub struct Back {
    code: Option<String>,
    state: Option<String>,
}

pub async fn callback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(back): Query<Back>,
) -> Response {
    let forget = cookie(&state, "", 0);
    match finish(&state, &headers, back).await {
        Ok((next, session)) => go(&next, &[session, forget]),
        Err(error) => {
            // People see the sign-in page with a reason, and the log has the details.
            let reason = match &error {
                ApiError::BadRequest(_) | ApiError::Forbidden(_) => "refused",
                _ => "failed",
            };
            tracing::warn!(?error, "single sign-on did not work");
            go(&format!("/?sso={reason}"), &[forget])
        }
    }
}

async fn finish(state: &AppState, headers: &HeaderMap, back: Back) -> ApiResult<(String, String)> {
    let sso = state
        .sso
        .as_ref()
        .ok_or(ApiError::NotFound("Single sign-on is not set up."))?;
    let service = discover(state).await?;
    let (Some(code), Some(secret)) = (back.code, back.state) else {
        return Err(bad("The sign-in was not completed."));
    };
    let ours = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok());
    let ours = ours
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='));
    if !ours
        .into_iter()
        .any(|(name, value)| name == COOKIE_NAME && value == secret)
    {
        return Err(bad("This sign-in was started in another browser."));
    }
    let used = doc! { "_id": digest(&secret), "expires_at": { "$gt": DateTime::now() } };
    let begun = state.db.sso_states().find_one_and_delete(used).await?;
    let begun = begun.ok_or_else(|| bad("The sign-in took too long."))?;

    let form = [
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", &redirect_uri(state)),
        ("client_id", &sso.client_id),
        ("client_secret", &sso.client_secret),
        ("code_verifier", &begun.verifier),
    ];
    let response = state
        .sso_client
        .post(&service.token_endpoint)
        .form(&form)
        .send()
        .await;
    let response = response
        .map_err(outside)?
        .error_for_status()
        .map_err(outside)?;
    let tokens: Tokens = response.json().await.map_err(outside)?;
    let claims = read(&tokens.id_token)?;
    // The token came straight from the service over a connection that proves who it is, so
    // its signature adds nothing (OpenID Connect Core, 3.1.3.7). What it says still counts.
    let for_us = match &claims.aud {
        Audience::One(id) => *id == sso.client_id,
        Audience::Many(ids) => ids.contains(&sso.client_id),
    };
    if claims.iss != service.issuer
        || !for_us
        || claims.exp < DateTime::now().timestamp_millis() / 1000
        || claims.nonce.as_deref() != Some(&begun.nonce)
    {
        return Err(bad(
            "The service sent a token that is not for this sign-in.",
        ));
    }
    let user = person(state, claims, sso.trust_email).await?;
    Ok((begun.next, start_session(state, user.id).await?))
}

fn read(token: &str) -> ApiResult<Claims> {
    let wrong = || bad("The service sent a token that can't be read.");
    let middle = token.split('.').nth(1).ok_or_else(wrong)?;
    let bytes = BASE64URL
        .decode(middle.trim_end_matches('='))
        .map_err(|_| wrong())?;
    serde_json::from_slice(&bytes).map_err(|_| wrong())
}

/// The account of whoever signed in: the one used before, the one with their email address,
/// or a new one.
async fn person(state: &AppState, claims: Claims, trust_email: bool) -> ApiResult<User> {
    let db = &state.db;
    let subject = format!("{}#{}", claims.iss, claims.sub);
    if let Some(user) = db.users().find_one(doc! { "sso": &subject }).await? {
        return Ok(user);
    }
    // Some services send it as text.
    let verified = claims
        .email_verified
        .is_some_and(|v| v == true || v == "true");
    let email = claims.email.map(|email| email.trim().to_lowercase());
    let email = email.filter(|email| email.contains('@') && (verified || trust_email));
    let email = email.ok_or_else(|| bad("The service does not vouch for the email address."))?;

    if let Some(user) = db.users().find_one(doc! { "email": &email }).await? {
        let mut set = doc! { "sso": &subject, "verified": true };
        let mut ops = Vec::new();
        if !user.verified {
            // Whoever made this account never showed that the address is theirs. It might
            // have been someone waiting for the real owner, so their way in is closed.
            set.insert("password_hash", "");
            ops.push(Op::DeleteMany(SESSIONS, doc! { "user_id": user.id }));
            ops.push(Op::DeleteMany(TOKENS, doc! { "user_id": user.id }));
            // Their tokens are worth nothing without them.
            ops.push(Op::DeleteMany(CONNECTIONS, doc! { "user_id": user.id }));
        }
        ops.push(Op::UpdateOne(
            USERS,
            doc! { "_id": user.id },
            doc! { "$set": set },
        ));
        db.write_all(&ops).await?;
        return Ok(user);
    }
    may_sign_up(state, &email, None).await?;
    let name = claims.name.unwrap_or_default();
    let name = Some(name.trim()).filter(|name| !name.is_empty());
    let user = User {
        id: ObjectId::new(),
        name: name
            .unwrap_or(email.split('@').next().unwrap_or("Someone"))
            .chars()
            .take(80)
            .collect(),
        email,
        // No password matches this, so the service stays the only way in until they set one.
        password_hash: String::new(),
        photo: None,
        verified: true,
        mail_me: true,
        sso: Some(subject),
        // They are asked right after they come back.
        agreed: None,
        via: Default::default(),
        created_at: DateTime::now(),
    };
    db.users().insert_one(&user).await?;
    Ok(user)
}
