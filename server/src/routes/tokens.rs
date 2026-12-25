//! Access tokens, for Git and for programs that use the API.

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, doc};
use serde::{Deserialize, Serialize};

use super::{Body, Path, iso, text};
use crate::{
    AppState,
    auth::{SessionUser, TOKEN_PREFIX, digest, new_token},
    error::{ApiResult, bad},
    models::AccessToken,
};

const MAX_TOKENS: u64 = 50;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Serialize)]
pub struct TokenView {
    /// The stored hash, which identifies the token but cannot be used as one.
    id: String,
    name: String,
    can_write: bool,
    created_at: String,
    last_used_at: Option<String>,
    expires_at: Option<String>,
}

impl From<&AccessToken> for TokenView {
    fn from(t: &AccessToken) -> Self {
        Self {
            id: t.id.clone(),
            name: t.name.clone(),
            can_write: t.can_write,
            created_at: iso(t.created_at),
            last_used_at: t.last_used_at.map(iso),
            expires_at: t.expires_at.map(iso),
        }
    }
}

#[derive(Serialize)]
pub struct NewTokenView {
    #[serde(flatten)]
    about: TokenView,
    /// Shown this once: only its hash is stored.
    token: String,
}

#[derive(Deserialize)]
pub struct NewToken {
    name: String,
    #[serde(default)]
    can_write: bool,
    /// Days until it stops working. Absent means never.
    days: Option<i64>,
}

pub async fn list(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
) -> ApiResult<Json<Vec<TokenView>>> {
    let tokens: Vec<AccessToken> = state
        .db
        .tokens()
        .find(doc! { "user_id": user.id })
        .sort(doc! { "created_at": -1 })
        .await?
        .try_collect()
        .await?;
    Ok(Json(tokens.iter().map(Into::into).collect()))
}

pub async fn create(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
    Body(input): Body<NewToken>,
) -> ApiResult<(StatusCode, Json<NewTokenView>)> {
    if input.days.is_some_and(|days| !(1..=3650).contains(&days)) {
        return Err(bad("A token can last from 1 to 3650 days."));
    }
    if state
        .db
        .tokens()
        .count_documents(doc! { "user_id": user.id })
        .await?
        >= MAX_TOKENS
    {
        return Err(bad(format!(
            "You can have at most {MAX_TOKENS} tokens. Delete one first."
        )));
    }
    let token = format!("{TOKEN_PREFIX}{}", new_token());
    let now = DateTime::now();
    let stored = AccessToken {
        id: digest(&token),
        user_id: user.id,
        name: text(&input.name, "Name", 1, 80)?,
        can_write: input.can_write,
        created_at: now,
        last_used_at: None,
        expires_at: input
            .days
            .map(|days| DateTime::from_millis(now.timestamp_millis() + days * DAY_MS)),
    };
    state.db.tokens().insert_one(&stored).await?;
    Ok((
        StatusCode::CREATED,
        Json(NewTokenView {
            about: (&stored).into(),
            token,
        }),
    ))
}

pub async fn remove(
    State(state): State<AppState>,
    SessionUser(user): SessionUser,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    state
        .db
        .tokens()
        .delete_one(doc! { "_id": id, "user_id": user.id })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
