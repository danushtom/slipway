//! How much a team can take on: capacity for one sprint, and velocity over the last ones.

use std::collections::HashMap;

use axum::{Json, extract::State};
use chrono::NaiveDate;
use futures_util::TryStreamExt;
use mongodb::bson::{Bson, Document, doc, oid::ObjectId, to_document};
use serde::{Deserialize, Serialize};

use super::{Body, Path, Query, object_id, zone_error};
use crate::{
    AppState,
    auth::{CurrentUser, project_for},
    db::{Db, Op, SPRINTS},
    error::{ApiError, ApiResult, bad},
    live,
    models::{Capacity, Role, Sprint},
};

const MISSING: ApiError = ApiError::NotFound("Sprint not found.");
/// Sprints the velocity chart goes back.
const HISTORY: i64 = 8;

#[derive(Serialize, Deserialize)]
pub struct CapacityView {
    user_id: String,
    /// Points the person gets done on a working day.
    per_day: f64,
    /// Days they are away, as YYYY-MM-DD.
    #[serde(default)]
    days_off: Vec<NaiveDate>,
}

/// Work given to one person in a sprint, or to nobody.
#[derive(Serialize)]
pub struct Load {
    user_id: Option<String>,
    items: i64,
    points: f64,
    done_points: f64,
}

#[derive(Serialize)]
pub struct CapacityPage {
    people: Vec<CapacityView>,
    load: Vec<Load>,
}

#[derive(Deserialize)]
pub struct CapacityInput {
    people: Vec<CapacityView>,
}

fn number(row: &Document, name: &str) -> f64 {
    row.get(name).and_then(Bson::as_f64).unwrap_or(0.0)
}

async fn page(db: &Db, sprint: &Sprint) -> ApiResult<Json<CapacityPage>> {
    let done = doc! { "$eq": ["$category", "done"] };
    let points = doc! { "$ifNull": ["$points", 0.0] };
    let rows: Vec<Document> = db
        .items()
        .aggregate([
            doc! { "$match": { "project_id": sprint.project_id, "sprint_id": sprint.id } },
            doc! { "$group": {
                "_id": "$assignee_id",
                "items": { "$sum": 1_i64 },
                "points": { "$sum": &points },
                "done_points": { "$sum": { "$cond": [done, &points, 0.0] } },
            } },
        ])
        .await?
        .try_collect()
        .await?;
    let load = rows.iter().map(|row| Load {
        user_id: row.get_object_id("_id").ok().map(|id| id.to_hex()),
        items: row.get_i64("items").unwrap_or(0),
        points: number(row, "points"),
        done_points: number(row, "done_points"),
    });
    let people = sprint.capacity.iter().map(|c| CapacityView {
        user_id: c.user_id.to_hex(),
        per_day: c.per_day,
        days_off: c
            .days_off
            .iter()
            .filter_map(|day| day.parse().ok())
            .collect(),
    });
    Ok(Json(CapacityPage {
        people: people.collect(),
        load: load.collect(),
    }))
}

pub async fn capacity(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
) -> ApiResult<Json<CapacityPage>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let filter = doc! { "_id": object_id(&id, "Sprint")?, "project_id": project.id };
    let sprint = state.db.sprints().find_one(filter).await?.ok_or(MISSING)?;
    page(&state.db, &sprint).await
}

pub async fn set_capacity(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
    Body(input): Body<CapacityInput>,
) -> ApiResult<Json<CapacityPage>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let filter = doc! { "_id": object_id(&id, "Sprint")?, "project_id": project.id };
    let mut sprint = db
        .sprints()
        .find_one(filter.clone())
        .await?
        .ok_or(MISSING)?;
    let mut people: HashMap<ObjectId, Capacity> = HashMap::new();
    for person in input.people {
        let user_id = object_id(&person.user_id, "Person")?;
        if !project.members.iter().any(|m| m.user_id == user_id) {
            return Err(bad("Capacity is only for members of the project."));
        }
        if !(0.0..=100.0).contains(&person.per_day) || person.days_off.len() > 366 {
            return Err(bad("Points per day must be from 0 to 100."));
        }
        let mut days_off: Vec<String> = person
            .days_off
            .iter()
            .map(|day| day.format("%Y-%m-%d").to_string())
            .collect();
        days_off.sort();
        days_off.dedup();
        people.insert(
            user_id,
            Capacity {
                user_id,
                per_day: person.per_day,
                days_off,
            },
        );
    }
    sprint.capacity = people.into_values().collect();
    sprint.capacity.sort_by_key(|c| c.user_id);
    let list = sprint
        .capacity
        .iter()
        .map(to_document)
        .collect::<Result<Vec<Document>, _>>()?;
    db.write_all(&[
        Op::UpdateOne(SPRINTS, filter, doc! { "$set": { "capacity": list } }),
        live::sprints_changed(project.id),
    ])
    .await?;
    page(db, &sprint).await
}

#[derive(Deserialize)]
pub struct VelocityParams {
    today: NaiveDate,
    tz: Option<String>,
}

/// What a sprint set out to do and what it did.
#[derive(Serialize)]
pub struct SprintResult {
    sprint_id: String,
    name: String,
    start: String,
    end: String,
    /// In the sprint at the end of its first day.
    planned_items: i64,
    planned_points: f64,
    /// Finished by the end of its last day.
    done_items: i64,
    done_points: f64,
}

pub async fn velocity(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Query(params): Query<VelocityParams>,
) -> ApiResult<Json<Vec<SprintResult>>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Viewer).await?;
    let today = params.today.format("%Y-%m-%d").to_string();
    let mut sprints: Vec<Sprint> = db
        .sprints()
        .find(doc! { "project_id": project.id, "start": { "$lte": today } })
        .sort(doc! { "start": -1, "_id": -1 })
        .limit(HISTORY)
        .await?
        .try_collect()
        .await?;
    sprints.reverse();
    let ids: Vec<ObjectId> = sprints.iter().map(|s| s.id).collect();
    let zone = params.tz.unwrap_or_else(|| "UTC".into());
    let day = doc! { "$dateToString": { "date": "$at", "format": "%Y-%m-%d", "timezone": zone } };
    let rows = async {
        db.sprint_log()
            .aggregate([
                doc! { "$match": { "project_id": project.id, "sprint_id": { "$in": ids } } },
                doc! { "$group": {
                    "_id": { "sprint": "$sprint_id", "day": day },
                    "items": { "$sum": "$items" },
                    "points": { "$sum": "$points" },
                    "done_items": { "$sum": "$done_items" },
                    "done_points": { "$sum": "$done_points" },
                } },
            ])
            .await?
            .try_collect::<Vec<Document>>()
            .await
    };
    let rows = rows.await.map_err(zone_error)?;
    let results = sprints.into_iter().map(|sprint| {
        // Totals up to and including a day are the sum of all changes until then.
        let until = |last: &str, name: &str| -> f64 {
            rows.iter()
                .filter(|row| {
                    row.get_document("_id").is_ok_and(|key| {
                        key.get_object_id("sprint") == Ok(sprint.id)
                            && key.get_str("day").is_ok_and(|day| day <= last)
                    })
                })
                .map(|row| match row.get(name) {
                    Some(Bson::Int64(n)) => *n as f64,
                    other => other.and_then(Bson::as_f64).unwrap_or(0.0),
                })
                .sum()
        };
        SprintResult {
            sprint_id: sprint.id.to_hex(),
            planned_items: until(&sprint.start, "items") as i64,
            planned_points: until(&sprint.start, "points"),
            done_items: until(&sprint.end, "done_items") as i64,
            done_points: until(&sprint.end, "done_points"),
            name: sprint.name,
            start: sprint.start,
            end: sprint.end,
        }
    });
    Ok(Json(results.collect()))
}
