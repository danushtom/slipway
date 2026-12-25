use std::collections::HashMap;

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{doc, oid::ObjectId};
use serde::{Deserialize, Serialize};

use super::{Body, Query, cut_page, iso, object_id};
use crate::{
    AppState,
    auth::CurrentUser,
    db::{NOTIFICATIONS, Op},
    error::ApiResult,
    live,
    models::{Notification, Reason, User},
};

#[derive(Serialize)]
pub struct NotificationView {
    id: String,
    /// Organisation and project key, such as "acme/WEB".
    path: String,
    number: i64,
    title: String,
    reason: Reason,
    detail: Option<String>,
    label: Option<String>,
    link: Option<String>,
    actor_name: String,
    actor_photo: Option<String>,
    read: bool,
    created_at: String,
}

#[derive(Serialize)]
pub struct NotificationPage {
    items: Vec<NotificationView>,
    next: Option<String>,
    /// How many are unread in all. On the first page only.
    #[serde(skip_serializing_if = "Option::is_none")]
    unread: Option<u64>,
}

#[derive(Deserialize)]
pub struct PageParams {
    after: Option<String>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
pub struct MarkRead {
    /// Absent means all of them.
    ids: Option<Vec<String>>,
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Query(params): Query<PageParams>,
) -> ApiResult<Json<NotificationPage>> {
    let db = &state.db;
    let limit = params.limit.unwrap_or(20).clamp(1, 100);
    let mut filter = doc! { "user_id": user.id };
    let mut unread = None;
    if let Some(after) = params.after {
        filter.insert("_id", doc! { "$lt": object_id(&after, "Page")? });
    } else {
        let filter = doc! { "user_id": user.id, "read": false };
        unread = Some(db.notifications().count_documents(filter).await?);
    }
    let mut rows: Vec<Notification> = db
        .notifications()
        .find(filter)
        .sort(doc! { "_id": -1 })
        .limit(i64::from(limit) + 1)
        .await?
        .try_collect()
        .await?;
    let next = cut_page(&mut rows, limit as usize, |n| n.id.to_hex());

    let actors: Vec<ObjectId> = rows.iter().map(|n| n.actor_id).collect();
    let actors: Vec<User> = db
        .users()
        .find(doc! { "_id": { "$in": actors } })
        .await?
        .try_collect()
        .await?;
    let photos: HashMap<ObjectId, Option<String>> =
        actors.iter().map(|u| (u.id, u.photo_url())).collect();
    let items = rows
        .into_iter()
        .map(|n| NotificationView {
            id: n.id.to_hex(),
            path: n.path,
            number: n.number,
            title: n.title,
            reason: n.reason,
            detail: n.detail,
            label: n.label,
            link: n.link,
            actor_photo: photos.get(&n.actor_id).cloned().flatten(),
            actor_name: n.actor_name,
            read: n.read,
            created_at: iso(n.created_at),
        })
        .collect();
    Ok(Json(NotificationPage {
        items,
        next,
        unread,
    }))
}

pub async fn mark_read(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Body(input): Body<MarkRead>,
) -> ApiResult<StatusCode> {
    let mut filter = doc! { "user_id": user.id, "read": false };
    if let Some(ids) = input.ids {
        let ids = ids.iter().map(|id| object_id(id, "Notification"));
        filter.insert("_id", doc! { "$in": ids.collect::<ApiResult<Vec<_>>>()? });
    }
    state
        .db
        .write_all(&[
            Op::UpdateMany(NOTIFICATIONS, filter, doc! { "$set": { "read": true } }),
            live::notified(user.id),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
