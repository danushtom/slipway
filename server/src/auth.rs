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
    http::{HeaderMap, Method, header, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use mongodb::bson::{DateTime, doc, oid::ObjectId};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::{
    AppState,
    db::Db,
    error::{ApiError, ApiResult},
    models::{Org, OrgRole, Project, Role, Session, User},
};

const COOKIE: &str = "slipway_session";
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
    Ok(cookie("", 0, state.secure_cookie))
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

/// The signed-in user. A handler that takes this can only run with a valid session.
pub struct CurrentUser(pub User);

impl FromRequestParts<AppState> for CurrentUser {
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
    Ok(org)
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
