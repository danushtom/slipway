use std::{sync::LazyLock, time::Duration};

use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{
        SaltString,
        rand_core::{OsRng, RngCore},
    },
};
use axum::{
    extract::{FromRequestParts, Request},
    http::{Extensions, HeaderMap, Method, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use mongodb::bson::{DateTime, doc, oid::ObjectId};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::{
    AppState,
    ai::door::Via,
    db::Db,
    error::{ApiError, ApiResult},
    limiter::source,
    models::{Org, OrgRole, Project, Role, Session, User},
    routes::oauth,
};

const COOKIE: &str = "slipway_session";
/// Makes tokens easy to recognise, also for programs that look for leaked secrets.
pub const TOKEN_PREFIX: &str = "slipway_";
/// Wrong tokens allowed from one source in 15 minutes.
const WRONG_TOKENS: u32 = 100;
const SESSION_LENGTH: Duration = Duration::from_secs(60 * 60 * 24 * 14);

/// Each hash takes about 20 MB, so only a few run at once. Without a limit, a burst of
/// sign-ins could use up the server's memory.
static HASHING: Semaphore = Semaphore::const_new(4);

/// Checked when an email is unknown, so sign-in takes as long either way and does not
/// reveal which addresses have accounts.
static DUMMY_HASH: LazyLock<String> =
    LazyLock::new(|| hash_blocking("no account uses this").expect("default Argon2 settings work"));

fn hash_blocking(password: &str) -> Result<String, argon2::password_hash::Error> {
    let salt = SaltString::generate(&mut OsRng);
    Ok(Argon2::default()
        .hash_password(password.as_bytes(), &salt)?
        .to_string())
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::Internal(e.to_string())
}

/// Argon2 is slow on purpose, so it runs off the async threads.
pub async fn hash_password(password: String) -> ApiResult<String> {
    let _permit = HASHING.acquire().await.map_err(internal)?;
    tokio::task::spawn_blocking(move || hash_blocking(&password))
        .await
        .map_err(internal)?
        .map_err(internal)
}

pub async fn verify_password(password: String, hash: Option<String>) -> ApiResult<bool> {
    let _permit = HASHING.acquire().await.map_err(internal)?;
    tokio::task::spawn_blocking(move || {
        // Someone who only ever used single sign-on has no password.
        let hash = hash.filter(|hash| !hash.is_empty());
        let known = hash.is_some();
        let hash = hash.unwrap_or_else(|| DUMMY_HASH.clone());
        let parsed = PasswordHash::new(&hash).map_err(internal)?;
        let matches = Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok();
        Ok(known && matches)
    })
    .await
    .map_err(internal)?
}

/// What is stored of a secret token, so that a leaked database holds no usable ones.
pub fn digest(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

pub fn new_token() -> String {
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Starts a session and returns the `Set-Cookie` value for it.
pub async fn start_session(state: &AppState, user_id: ObjectId) -> ApiResult<String> {
    let token = new_token();
    let expires = DateTime::now().timestamp_millis() + SESSION_LENGTH.as_millis() as i64;
    state
        .db
        .sessions()
        .insert_one(Session {
            id: digest(&token),
            user_id,
            expires_at: DateTime::from_millis(expires),
        })
        .await?;
    Ok(cookie(
        &token,
        SESSION_LENGTH.as_secs(),
        state.secure_cookie,
    ))
}

pub async fn end_session(state: &AppState, headers: &HeaderMap) -> ApiResult<String> {
    if let Some(id) = session_id(headers) {
        state.db.sessions().delete_one(doc! { "_id": id }).await?;
    }
    Ok(no_session(state))
}

/// The `Set-Cookie` value that makes a browser forget its session.
pub fn no_session(state: &AppState) -> String {
    cookie("", 0, state.secure_cookie)
}

fn cookie(value: &str, max_age: u64, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")
}

/// Id of the session a request belongs to: the hash of its cookie.
pub fn session_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, value)| *name == COOKIE && !value.is_empty())
        .map(|(_, value)| digest(value))
}

/// Someone an app acts for. Only the server itself puts this into a request, when it has
/// checked already who is asking; nothing that comes from outside can.
#[derive(Clone)]
pub struct Acting {
    pub user: User,
    pub can_write: bool,
}

impl Acting {
    pub fn new(mut user: User, via: Via, can_write: bool) -> Self {
        user.via = via;
        Self { user, can_write }
    }
}

/// Whether a request leaves everything as it is. A few questions are too long for an address
/// and are sent like a change.
fn only_reads(method: &Method, path: &str) -> bool {
    let questions = ["/search", "/search/export", "/breakdown"];
    matches!(*method, Method::GET | Method::HEAD)
        || (method == Method::POST && questions.iter().any(|end| path.ends_with(end)))
}

const READS_ONLY: ApiError = ApiError::Forbidden("This access token can only read.");

/// The token a request brings along.
fn bearer(headers: &HeaderMap) -> ApiResult<Option<&str>> {
    let Some(header) = headers.get(header::AUTHORIZATION) else {
        return Ok(None);
    };
    let token = header.to_str().ok().and_then(|value| value.split_once(' '));
    let token = token.filter(|(way, _)| way.eq_ignore_ascii_case("bearer"));
    let (_, token) = token.ok_or(ApiError::Unauthorized("Send the token as a bearer token."))?;
    Ok(Some(token.trim()))
}

/// Counts wrong tokens by where they come from, so that nobody can go on guessing.
fn count_wrong<T>(
    state: &AppState,
    extensions: &Extensions,
    found: &ApiResult<T>,
) -> ApiResult<()> {
    if matches!(found, Err(ApiError::Unauthorized(_))) {
        let from = format!("token {}", source(extensions));
        state.limiter.hit(&from, WRONG_TOKENS)?;
    }
    Ok(())
}

/// Who an AI app acts for. It brings an access token, or one it got when the person
/// connected it. Unlike the rest of the API this never goes by a browser's session.
pub async fn acting_for(
    state: &AppState,
    headers: &HeaderMap,
    extensions: &Extensions,
) -> ApiResult<Acting> {
    let token = bearer(headers)?.ok_or(ApiError::Unauthorized("Connect this app first."))?;
    let found = if token.starts_with(oauth::TOKEN_PREFIX) {
        oauth::acting(state, token).await
    } else {
        let found = token_owner(state, token).await;
        found.map(|(user, can_write)| Acting::new(user, Via::App, can_write))
    };
    count_wrong(state, extensions, &found)?;
    let acting = found?;
    let user = format!("user {}", acting.user.id);
    state.limiter.hit(&user, state.rate_limit)?;
    Ok(acting)
}

/// Whoever sent the request, known by their session or by an access token.
pub struct CurrentUser(pub User);

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        let writing = !only_reads(&parts.method, parts.uri.path());
        if let Some(Acting { user, can_write }) = parts.extensions.get() {
            return match writing && !can_write {
                true => Err(READS_ONLY),
                false => Ok(Self(user.clone())),
            };
        }
        let Some(token) = bearer(&parts.headers)? else {
            let user = SessionUser::from_request_parts(parts, state).await?.0;
            state
                .limiter
                .hit(&format!("user {}", user.id), state.rate_limit)?;
            return Ok(Self(user));
        };
        let user = user_for_token(state, token, writing).await;
        count_wrong(state, &parts.extensions, &user)?;
        let user = user?;
        state
            .limiter
            .hit(&format!("user {}", user.id), state.rate_limit)?;
        Ok(Self(user))
    }
}

/// The owner of an access token, if it is valid and allows what it is used for.
pub async fn user_for_token(state: &AppState, token: &str, writing: bool) -> ApiResult<User> {
    let (user, can_write) = token_owner(state, token).await?;
    if writing && !can_write {
        return Err(READS_ONLY);
    }
    Ok(user)
}

/// The owner of an access token, and whether it may change anything.
async fn token_owner(state: &AppState, token: &str) -> ApiResult<(User, bool)> {
    const WRONG: ApiError = ApiError::Unauthorized("That access token is not valid.");
    if !token.starts_with(TOKEN_PREFIX) {
        return Err(WRONG);
    }
    let now = DateTime::now();
    let filter = doc! {
        "_id": digest(token),
        "$or": [{ "expires_at": null }, { "expires_at": { "$gt": now } }],
    };
    let found = state
        .db
        .tokens()
        .find_one(filter.clone())
        .await?
        .ok_or(WRONG)?;
    // Once a minute is precise enough, and saves a write for every request.
    let minute_ago = now.timestamp_millis() - 60_000;
    if found
        .last_used_at
        .is_none_or(|at| at.timestamp_millis() < minute_ago)
    {
        let used = doc! { "$set": { "last_used_at": now } };
        state.db.tokens().update_one(filter, used).await?;
    }
    let owner = doc! { "_id": found.user_id };
    let owner = state.db.users().find_one(owner).await?.ok_or(WRONG)?;
    Ok((owner, found.can_write))
}

/// Someone signed in with a browser. Used where an access token must not be enough, such as
/// for changing the password or making more tokens.
pub struct SessionUser(pub User);

impl FromRequestParts<AppState> for SessionUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        const SIGN_IN: ApiError = ApiError::Unauthorized("Please sign in.");
        let id = session_id(&parts.headers).ok_or(SIGN_IN)?;
        // MongoDB removes expired sessions about once a minute, so check the time here too.
        let session = state
            .db
            .sessions()
            .find_one(doc! { "_id": id, "expires_at": { "$gt": DateTime::now() } })
            .await?
            .ok_or(SIGN_IN)?;
        let user = state
            .db
            .users()
            .find_one(doc! { "_id": session.user_id })
            .await?
            .ok_or(SIGN_IN)?;
        Ok(Self(user))
    }
}

/// Loads an organisation the user belongs to. Everyone else gets "not found", so nobody can
/// tell which organisations exist.
pub async fn org_for(db: &Db, user: &User, slug: &str, needed: OrgRole) -> ApiResult<Org> {
    let org = db
        .orgs()
        .find_one(doc! { "slug": slug.to_lowercase(), "members.user_id": user.id })
        .await?
        .ok_or(ApiError::NotFound("Organisation not found."))?;
    if org.role_of(user.id) < Some(needed) {
        return Err(ApiError::Forbidden(
            "Your role in this organisation does not allow that.",
        ));
    }
    if user.via == Via::App && !org.ai.apps {
        return Err(ApiError::Forbidden(
            "AI apps from outside are not allowed here. An admin can allow them in Settings, AI.",
        ));
    }
    Ok(org)
}

/// Who is asking, and in which organisation.
pub struct Here {
    pub org: Org,
    pub user: User,
    pub role: OrgRole,
}

pub async fn here(db: &Db, user: User, slug: &str) -> ApiResult<Here> {
    let org = org_for(db, &user, slug, OrgRole::Member).await?;
    let role = org.role_of(user.id).unwrap_or(OrgRole::Member);
    Ok(Here { org, user, role })
}

/// A project, and the role in its organisation of the person who asked for it.
pub struct Access {
    pub org_role: OrgRole,
    pub project: Project,
}

impl Access {
    /// What the person may do here. Admins of the organisation are admins of every project.
    pub fn role_of(&self, user: &User) -> Option<Role> {
        if self.org_role >= OrgRole::Admin {
            return Some(Role::Admin);
        }
        self.project
            .members
            .iter()
            .find(|m| m.user_id == user.id)
            .map(|m| m.role)
    }
}

/// Whether someone other than the person asking could open a project.
pub fn can_open(org: &Org, project: &Project, user_id: ObjectId) -> bool {
    match org.role_of(user_id) {
        None => false,
        Some(role) if role >= OrgRole::Admin => true,
        Some(_) => project.members.iter().any(|m| m.user_id == user_id),
    }
}

/// The one way to reach a project. It goes through the organisation first, so being listed
/// in a project is worth nothing to someone who is no longer in its organisation. Outsiders
/// get "not found", and people without enough access get "forbidden".
pub async fn project_access(
    db: &Db,
    user: &User,
    org: &str,
    key: &str,
    needed: Role,
) -> ApiResult<Access> {
    let org = org_for(db, user, org, OrgRole::Member).await?;
    let missing = || ApiError::NotFound("Project not found.");
    let access = Access {
        org_role: org.role_of(user.id).ok_or_else(missing)?,
        project: db
            .projects()
            .find_one(doc! { "org_id": org.id, "key": key.to_uppercase() })
            .await?
            .ok_or_else(missing)?,
    };
    if access.role_of(user).ok_or_else(missing)? < needed {
        return Err(ApiError::Forbidden(
            "Your role in this project does not allow that.",
        ));
    }
    Ok(access)
}

pub async fn project_for(
    db: &Db,
    user: &User,
    org: &str,
    key: &str,
    needed: Role,
) -> ApiResult<Project> {
    Ok(project_access(db, user, org, key, needed).await?.project)
}

/// Blocks other websites from sending writes with the user's cookie. `SameSite=Lax` covers
/// most cases; this also covers other apps on localhost, which count as the same site.
pub async fn reject_cross_origin_writes(request: Request, next: Next) -> Response {
    if is_cross_origin_write(&request) {
        return ApiError::Forbidden("Requests from other websites are not allowed.")
            .into_response();
    }
    next.run(request).await
}

fn is_cross_origin_write(request: &Request) -> bool {
    if matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) {
        return false;
    }
    let text = |name| request.headers().get(name).and_then(|v| v.to_str().ok());
    // Browsers always send Origin on writes; other clients do not carry the user's cookie.
    text(header::ORIGIN)
        .is_some_and(|origin| origin.split_once("://").map(|(_, host)| host) != text(header::HOST))
}
