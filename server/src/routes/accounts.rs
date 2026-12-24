use axum::{
    Json,
    extract::State,
    http::{Extensions, HeaderMap, StatusCode, header::SET_COOKIE},
    response::IntoResponse,
};
use mongodb::bson::{DateTime, doc, oid::ObjectId};
use serde::{Deserialize, Serialize};

use super::{Body, text};
use crate::{
    AppState,
    auth::{self, CurrentUser},
    db::{Op, SESSIONS, USERS, is_duplicate_key},
    error::{ApiError, ApiResult, bad},
    limiter::source,
    models::User,
};

// Attempts allowed in 15 minutes.
const SIGN_INS_PER_ACCOUNT: u32 = 10;
const SIGN_INS_PER_SOURCE: u32 = 100;
const SIGN_UPS_PER_SOURCE: u32 = 20;

#[derive(Serialize)]
pub struct UserView {
    id: String,
    photo: Option<String>,
    name: String,
    email: String,
}

impl From<User> for UserView {
    fn from(user: User) -> Self {
        Self {
            id: user.id.to_hex(),
            photo: user.photo_url(),
            name: user.name,
            email: user.email,
        }
    }
}

#[derive(Deserialize)]
pub struct SignUp {
    name: String,
    email: String,
    password: String,
}

#[derive(Deserialize)]
pub struct SignIn {
    email: String,
    password: String,
}

#[derive(Deserialize)]
pub struct Rename {
    name: String,
}

#[derive(Deserialize)]
pub struct PasswordChange {
    current: String,
    new: String,
}

fn check_new_password(password: &str) -> ApiResult<()> {
    // The upper limit stops very long passwords from tying up the hashing threads.
    if (10..=256).contains(&password.chars().count()) {
        Ok(())
    } else {
        Err(bad("Password must be between 10 and 256 characters."))
    }
}

pub async fn sign_up(
    State(state): State<AppState>,
    extensions: Extensions,
    Body(input): Body<SignUp>,
) -> ApiResult<impl IntoResponse> {
    let name = text(&input.name, "Name", 1, 80)?;
    let email = text(&input.email, "Email", 3, 254)?.to_lowercase();
    if !email
        .split_once('@')
        .is_some_and(|(user, host)| !user.is_empty() && !host.is_empty())
    {
        return Err(bad("Enter a valid email address."));
    }
    check_new_password(&input.password)?;
    state.limiter.hit(
        &format!("sign-up {}", source(&extensions)),
        SIGN_UPS_PER_SOURCE,
    )?;

    let user = User {
        id: ObjectId::new(),
        email,
        name,
        password_hash: auth::hash_password(input.password).await?,
        photo: None,
        created_at: DateTime::now(),
    };
    state.db.users().insert_one(&user).await.map_err(|e| {
        if is_duplicate_key(&e) {
            ApiError::Conflict("An account with that email already exists.".into())
        } else {
            e.into()
        }
    })?;
    let cookie = auth::start_session(&state, user.id).await?;
    Ok((
        StatusCode::CREATED,
        [(SET_COOKIE, cookie)],
        Json(UserView::from(user)),
    ))
}

pub async fn sign_in(
    State(state): State<AppState>,
    extensions: Extensions,
    Body(input): Body<SignIn>,
) -> ApiResult<impl IntoResponse> {
    const WRONG: ApiError = ApiError::Unauthorized("That email and password do not match.");
    let email = input.email.trim().to_lowercase();
    if input.password.chars().count() > 256 || email.len() > 254 {
        return Err(WRONG);
    }
    // Counted per account and source together, so a stranger cannot lock someone out of
    // their own account from elsewhere.
    let source = source(&extensions);
    let account = format!("sign-in {source} {email}");
    state
        .limiter
        .hit(&format!("sign-in {source}"), SIGN_INS_PER_SOURCE)?;
    state.limiter.hit(&account, SIGN_INS_PER_ACCOUNT)?;

    let user = state.db.users().find_one(doc! { "email": email }).await?;
    let hash = user.as_ref().map(|u| u.password_hash.clone());
    let matches = auth::verify_password(input.password, hash).await?;
    let user = user.filter(|_| matches).ok_or(WRONG)?;
    state.limiter.clear(&account);
    let cookie = auth::start_session(&state, user.id).await?;
    Ok(([(SET_COOKIE, cookie)], Json(UserView::from(user))))
}

pub async fn sign_out(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<impl IntoResponse> {
    let cookie = auth::end_session(&state, &headers).await?;
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, cookie)]))
}

pub async fn me(CurrentUser(user): CurrentUser) -> Json<UserView> {
    Json(user.into())
}

pub async fn rename(
    State(state): State<AppState>,
    CurrentUser(mut user): CurrentUser,
    Body(input): Body<Rename>,
) -> ApiResult<Json<UserView>> {
    user.name = text(&input.name, "Name", 1, 80)?;
    let update = doc! { "$set": { "name": &user.name } };
    state
        .db
        .users()
        .update_one(doc! { "_id": user.id }, update)
        .await?;
    Ok(Json(user.into()))
}

/// Changes the password and signs the person out everywhere except here.
pub async fn change_password(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    headers: HeaderMap,
    Body(input): Body<PasswordChange>,
) -> ApiResult<StatusCode> {
    check_new_password(&input.new)?;
    let attempts = format!("password {}", user.id);
    state.limiter.hit(&attempts, SIGN_INS_PER_ACCOUNT)?;
    if input.current.chars().count() > 256
        || !auth::verify_password(input.current, Some(user.password_hash)).await?
    {
        return Err(bad("Your current password is not right."));
    }
    state.limiter.clear(&attempts);
    let hash = auth::hash_password(input.new).await?;
    let others = doc! { "user_id": user.id, "_id": { "$ne": auth::session_id(&headers) } };
    state
        .db
        .write_all(&[
            Op::UpdateOne(
                USERS,
                doc! { "_id": user.id },
                doc! { "$set": { "password_hash": hash } },
            ),
            Op::DeleteMany(SESSIONS, others),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
