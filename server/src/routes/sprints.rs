use axum::{Json, extract::State, http::StatusCode};
use chrono::NaiveDate;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{Bson, Document, doc, oid::ObjectId, to_document},
    error::ErrorKind,
};
use serde::{Deserialize, Serialize};

use super::{Body, Path, Query, object_id, text};
use crate::{
    AppState,
    auth::{CurrentUser, project_for},
    db::{ITEMS, Op, SPRINT_LOG, SPRINTS},
    error::{ApiError, ApiResult, bad},
    live,
    models::{Role, Sprint},
};

#[derive(Serialize)]
pub struct SprintView {
    id: String,
    name: String,
    goal: String,
    start: String,
    end: String,
}

impl From<Sprint> for SprintView {
    fn from(s: Sprint) -> Self {
        Self {
            id: s.id.to_hex(),
            name: s.name,
            goal: s.goal,
            start: s.start,
            end: s.end,
        }
    }
}

#[derive(Deserialize)]
pub struct SprintInput {
    name: String,
    #[serde(default)]
    goal: String,
    start: NaiveDate,
    end: NaiveDate,
}

impl SprintInput {
    fn build(self, id: ObjectId, project_id: ObjectId) -> ApiResult<Sprint> {
        if self.end < self.start {
            return Err(bad("The end date must not be before the start date."));
        }
        Ok(Sprint {
            id,
            project_id,
            name: text(&self.name, "Name", 1, 80)?,
            goal: text(&self.goal, "Goal", 0, 500)?,
            start: self.start.format("%Y-%m-%d").to_string(),
            end: self.end.format("%Y-%m-%d").to_string(),
        })
    }
}

const MISSING: ApiError = ApiError::NotFound("Sprint not found.");

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
) -> ApiResult<Json<Vec<SprintView>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let sprints: Vec<Sprint> = state
        .db
        .sprints()
        .find(doc! { "project_id": project.id })
        .sort(doc! { "start": 1, "_id": 1 })
        .await?
        .try_collect()
        .await?;
    Ok(Json(sprints.into_iter().map(Into::into).collect()))
}

#[derive(Serialize)]
pub struct Progress {
    sprint_id: String,
    total: i64,
    done: i64,
}

/// How much of each sprint is done. Sprints without items are left out.
pub async fn progress(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
) -> ApiResult<Json<Vec<Progress>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let is_done = doc! { "$cond": [{ "$eq": ["$state", "done"] }, 1_i64, 0_i64] };
    let rows: Vec<Document> = state
        .db
        .items()
        .aggregate([
            doc! { "$match": { "project_id": project.id, "sprint_id": { "$ne": null } } },
            doc! { "$group": {
                "_id": "$sprint_id", "total": { "$sum": 1_i64 }, "done": { "$sum": is_done },
            } },
        ])
        .await?
        .try_collect()
        .await?;
    let read = |row: &Document| {
        Some(Progress {
            sprint_id: row.get_object_id("_id").ok()?.to_hex(),
            total: row.get_i64("total").ok()?,
            done: row.get_i64("done").ok()?,
        })
    };
    Ok(Json(rows.iter().filter_map(read).collect()))
}

#[derive(Deserialize)]
pub struct BurndownParams {
    /// Time zone that decides where one day ends, such as "Europe/Oslo".
    tz: Option<String>,
}

/// How much a sprint's totals changed on one day.
#[derive(Serialize)]
pub struct DayChange {
    day: String,
    items: i64,
    points: f64,
    done_items: i64,
    done_points: f64,
}

/// Changes to a sprint by day, oldest first. Adding them up gives the totals on any day.
pub async fn burndown(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
    Query(params): Query<BurndownParams>,
) -> ApiResult<Json<Vec<DayChange>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let filter = doc! { "_id": object_id(&id, "Sprint")?, "project_id": project.id };
    let sprint = state.db.sprints().find_one(filter).await?.ok_or(MISSING)?;
    let zone = params.tz.unwrap_or_else(|| "UTC".into());
    let day = doc! { "$dateToString": { "date": "$at", "format": "%Y-%m-%d", "timezone": zone } };
    let rows: Result<Vec<Document>, _> = async {
        state
            .db
            .sprint_log()
            .aggregate([
                doc! { "$match": { "project_id": project.id, "sprint_id": sprint.id } },
                doc! { "$group": {
                    "_id": day,
                    "items": { "$sum": "$items" },
                    "points": { "$sum": "$points" },
                    "done_items": { "$sum": "$done_items" },
                    "done_points": { "$sum": "$done_points" },
                } },
                doc! { "$sort": { "_id": 1 } },
            ])
            .await?
            .try_collect()
            .await
    }
    .await;
    let rows = rows.map_err(|e: mongodb::error::Error| match &*e.kind {
        // MongoDB's code for a time zone it does not know.
        ErrorKind::Command(c) if c.code == 40485 => bad("That time zone is not known."),
        _ => e.into(),
    })?;
    let number = |row: &Document, name: &str| row.get(name).and_then(Bson::as_f64).unwrap_or(0.0);
    let count = |row: &Document, name: &str| row.get_i64(name).unwrap_or(0);
    Ok(Json(
        rows.iter()
            .map(|row| DayChange {
                day: row.get_str("_id").unwrap_or_default().to_owned(),
                items: count(row, "items"),
                points: number(row, "points"),
                done_items: count(row, "done_items"),
                done_points: number(row, "done_points"),
            })
            .collect(),
    ))
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<SprintInput>,
) -> ApiResult<(StatusCode, Json<SprintView>)> {
    let project = project_for(&state.db, &user, &org, &key, Role::Member).await?;
    let sprint = input.build(ObjectId::new(), project.id)?;
    state
        .db
        .write_all(&[
            Op::Insert(SPRINTS, to_document(&sprint)?),
            live::sprints_changed(project.id),
        ])
        .await?;
    Ok((StatusCode::CREATED, Json(sprint.into())))
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
    Body(input): Body<SprintInput>,
) -> ApiResult<Json<SprintView>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Member).await?;
    let sprint = input.build(object_id(&id, "Sprint")?, project.id)?;
    let filter = doc! { "_id": sprint.id, "project_id": project.id };
    if state.db.sprints().find_one(filter.clone()).await?.is_none() {
        return Err(MISSING);
    }
    let set = to_document(&sprint)?;
    state
        .db
        .write_all(&[
            Op::UpdateOne(SPRINTS, filter, doc! { "$set": set }),
            live::sprints_changed(project.id),
        ])
        .await?;
    Ok(Json(sprint.into()))
}

/// Deletes a sprint. Its work items go back to the backlog.
pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    let project = project_for(&state.db, &user, &org, &key, Role::Member).await?;
    let filter = doc! { "_id": object_id(&id, "Sprint")?, "project_id": project.id };
    let sprint = state
        .db
        .sprints()
        .find_one(filter.clone())
        .await?
        .ok_or(MISSING)?;
    state
        .db
        .write_all(&[
            Op::DeleteOne(SPRINTS, filter),
            Op::DeleteMany(
                SPRINT_LOG,
                doc! { "project_id": project.id, "sprint_id": sprint.id },
            ),
            live::sprints_changed(project.id),
            Op::UpdateMany(
                ITEMS,
                doc! { "project_id": project.id, "sprint_id": sprint.id },
                doc! { "$set": { "sprint_id": null }, "$inc": { "rev": 1_i64 } },
            ),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
