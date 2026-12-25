use axum::{Json, extract::State};
use futures_util::TryStreamExt;
use mongodb::bson::{Document, doc, oid::ObjectId};
use serde::{Deserialize, Serialize};

use super::{Page, Path, Query, cut_page, iso, object_id};
use crate::{
    AppState,
    auth::{CurrentUser, org_for},
    error::ApiResult,
    models::OrgRole,
};

#[derive(Serialize)]
pub struct EntryView {
    id: String,
    at: String,
    actor_name: String,
    /// What was done, such as "member.role".
    action: String,
    /// What it was done to.
    target: String,
}

#[derive(Deserialize)]
pub struct Params {
    after: Option<String>,
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(org): Path<String>,
    Query(params): Query<Params>,
) -> ApiResult<Json<Page<EntryView>>> {
    const LIMIT: usize = 50;
    let org = org_for(&state.db, &user, &org, OrgRole::Admin).await?;
    let mut filter = doc! { "org_id": org.id };
    if let Some(after) = params.after {
        filter.insert("_id", doc! { "$lt": object_id(&after, "Page")? });
    }
    let (newest, limit) = (doc! { "_id": -1 }, LIMIT as i64 + 1);
    let rows = state
        .db
        .audit()
        .find(filter)
        .sort(newest)
        .limit(limit)
        .await?;
    let mut rows: Vec<Document> = rows.try_collect().await?;
    let id = |row: &Document| {
        row.get_object_id("_id")
            .map(ObjectId::to_hex)
            .unwrap_or_default()
    };
    let next = cut_page(&mut rows, LIMIT, id);
    let word = |row: &Document, name: &str| row.get_str(name).unwrap_or_default().to_owned();
    let view = |row: &Document| EntryView {
        id: id(row),
        at: row
            .get_datetime("at")
            .map(|at| iso(*at))
            .unwrap_or_default(),
        actor_name: word(row, "actor_name"),
        action: word(row, "action"),
        target: word(row, "target"),
    };
    Ok(Json(Page {
        items: rows.iter().map(view).collect(),
        next,
    }))
}
