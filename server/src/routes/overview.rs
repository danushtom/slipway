//! How an organisation is doing: all projects that someone can open, added up. The same weeks are
//! there for a single project, for its own dashboards.

use std::collections::HashMap;

use axum::{Json, extract::State};
use chrono::{Datelike, Days, NaiveDate};
use futures_util::TryStreamExt;
use mongodb::bson::{Bson, DateTime, Document, doc, oid::ObjectId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Path, Query, iso, zone_error};
use crate::{
    AppState,
    auth::{CurrentUser, org_for, project_for},
    db::{Db, ITEMS, PULLS, RUNS},
    error::ApiResult,
    models::{OrgRole, Project, Role, Sprint, User, WorkItem},
};

const WEEKS: u64 = 12;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Something that is being worked on, and that nobody touched for as long, may be stuck.
const STILL_DAYS: i64 = 14;

/// What the clock of whoever asks says.
#[derive(Deserialize)]
pub struct Clock {
    today: NaiveDate,
    #[serde(default = "utc")]
    tz: String,
}

fn utc() -> String {
    "UTC".into()
}

fn whole(row: &Document, name: &str) -> i64 {
    let value = row.get(name);
    value
        .and_then(|v| v.as_i64().or(v.as_i32().map(i64::from)))
        .unwrap_or(0)
}

async fn rows(
    db: &Db,
    name: &str,
    steps: Vec<Document>,
) -> Result<Vec<Document>, mongodb::error::Error> {
    db.records(name).aggregate(steps).await?.try_collect().await
}

/// Items that were made and finished in each of the last weeks. An item counts as finished on the
/// day of its last move, if it still is.
async fn weeks(db: &Db, projects: &[ObjectId], clock: &Clock) -> ApiResult<Vec<Value>> {
    let monday = clock.today - Days::new(clock.today.weekday().num_days_from_monday().into());
    let names: Vec<String> = (0..WEEKS)
        .rev()
        .map(|n| (monday - Days::new(n * 7)).to_string())
        .collect();
    // A day more, as the week may begin earlier where someone is. What is too old has no name below.
    let from =
        DateTime::from_millis(DateTime::now().timestamp_millis() - (WEEKS as i64 * 7 + 1) * DAY_MS);
    let week = |field: &str| {
        let start = doc! { "$dateTrunc": { "date": field, "unit": "week", "startOfWeek": "monday", "timezone": &clock.tz } };
        doc! { "$group": { "_id": { "$dateToString": { "date": start, "format": "%Y-%m-%d", "timezone": &clock.tz } }, "n": { "$sum": 1 } } }
    };
    let made = vec![
        doc! { "$match": { "project_id": { "$in": projects }, "created_at": { "$gte": from } } },
        week("$created_at"),
    ];
    let moved = doc! { "$lookup": {
        "from": crate::db::ACTIVITY, "localField": "_id", "foreignField": "item_id", "as": "moves",
        "pipeline": [{ "$match": { "changes.field": "state" } }, { "$sort": { "at": -1 } }, { "$limit": 1 }, { "$project": { "at": 1 } }],
    } };
    let finished = vec![
        doc! { "$match": { "project_id": { "$in": projects }, "category": "done", "updated_at": { "$gte": from } } },
        doc! { "$project": { "created_at": 1 } },
        moved,
        doc! { "$set": { "at": { "$ifNull": [{ "$first": "$moves.at" }, "$created_at"] } } },
        doc! { "$match": { "at": { "$gte": from } } },
        week("$at"),
    ];
    let (made, finished) =
        tokio::try_join!(rows(db, ITEMS, made), rows(db, ITEMS, finished)).map_err(zone_error)?;
    let of = |all: &[Document], name: &str| {
        all.iter()
            .find(|row| row.get_str("_id") == Ok(name))
            .map_or(0, |row| whole(row, "n"))
    };
    Ok(names.iter().map(|name| json!({ "from": name, "created": of(&made, name), "finished": of(&finished, name) })).collect())
}

/// The weeks of one project.
pub async fn flow(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Query(clock): Query<Clock>,
) -> ApiResult<Json<Vec<Value>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    Ok(Json(weeks(&state.db, &[project.id], &clock).await?))
}

pub async fn show(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(org): Path<String>,
    Query(clock): Query<Clock>,
) -> ApiResult<Json<Value>> {
    let db = &state.db;
    let org = org_for(db, &user, &org, OrgRole::Member).await?;
    let mut filter = doc! { "org_id": org.id };
    if org.role_of(user.id).unwrap_or(OrgRole::Member) < OrgRole::Admin {
        filter.insert("members.user_id", user.id);
    }
    let projects: Vec<Project> = db
        .projects()
        .find(filter)
        .sort(doc! { "name": 1 })
        .await?
        .try_collect()
        .await?;
    let ids: Vec<ObjectId> = projects.iter().map(|one| one.id).collect();
    let key_of: HashMap<ObjectId, &str> = projects
        .iter()
        .map(|one| (one.id, one.key.as_str()))
        .collect();
    let key = |id: ObjectId| key_of.get(&id).copied().unwrap_or_default();
    let inside = || doc! { "project_id": { "$in": &ids } };
    let and = |more: Document| {
        let mut all = inside();
        all.extend(more);
        all
    };
    let now = DateTime::now().timestamp_millis();
    let ago = |days: i64| DateTime::from_millis(now - days * DAY_MS);

    let counts = vec![
        doc! { "$match": inside() },
        doc! { "$group": {
            "_id": "$project_id", "all": { "$sum": 1 }, "done": { "$sum": { "$cond": [{ "$eq": ["$category", "done"] }, 1, 0] } },
            "active": { "$sum": { "$cond": [{ "$eq": ["$category", "active"] }, 1, 0] } },
            "bugs": { "$sum": { "$cond": [{ "$and": [{ "$eq": ["$type", "bug"] }, { "$ne": ["$category", "done"] }] }, 1, 0] } },
        } },
    ];
    let people = vec![
        doc! { "$match": and(doc! { "category": { "$ne": "done" }, "assignee_id": { "$ne": Bson::Null } }) },
        doc! { "$group": { "_id": { "who": "$assignee_id", "project": "$project_id" }, "n": { "$sum": 1 }, "active": { "$sum": { "$cond": [{ "$eq": ["$category", "active"] }, 1, 0] } } } },
        doc! { "$sort": { "n": -1 } },
        // Each leads to the project where they have most to do.
        doc! { "$group": { "_id": "$_id.who", "n": { "$sum": "$n" }, "active": { "$sum": "$active" }, "project": { "$first": "$_id.project" } } },
        doc! { "$sort": { "n": -1, "_id": 1 } },
        doc! { "$limit": 10 },
    ];
    let runs = vec![
        doc! { "$match": and(doc! { "created_at": { "$gte": ago(14) }, "status": { "$in": ["passed", "failed"] } }) },
        doc! { "$group": { "_id": "$project_id", "passed": { "$sum": { "$cond": [{ "$eq": ["$status", "passed"] }, 1, 0] } }, "failed": { "$sum": { "$cond": [{ "$eq": ["$status", "failed"] }, 1, 0] } } } },
        doc! { "$sort": { "failed": -1 } },
    ];
    let pulls = vec![
        doc! { "$match": and(doc! { "status": "open" }) },
        doc! { "$group": { "_id": "$project_id", "n": { "$sum": 1 }, "mine": { "$sum": { "$cond": [{ "$in": [user.id, { "$map": { "input": { "$filter": { "input": "$reviewers", "as": "r", "cond": { "$eq": [{ "$ifNull": ["$$r.vote", Bson::Null] }, Bson::Null] } } }, "as": "r", "in": "$$r.user_id" } }] }, 1, 0] } } } },
        doc! { "$sort": { "mine": -1, "n": -1 } },
    ];
    let (counts, people, runs, pulls) = tokio::try_join!(
        rows(db, ITEMS, counts),
        rows(db, ITEMS, people),
        rows(db, RUNS, runs),
        rows(db, PULLS, pulls)
    )?;

    // The items themselves, for what someone can go on with at once.
    let light = doc! { "description": 0, "fields": 0, "followers": 0 };
    let mine = and(doc! { "assignee_id": user.id, "category": { "$ne": "done" } });
    let my_count = db.items().count_documents(mine.clone()).await?;
    let mine: Vec<WorkItem> = db
        .items()
        .find(mine)
        .projection(light.clone())
        .sort(doc! { "category": 1, "priority": 1, "rank": 1 })
        .limit(8)
        .await?
        .try_collect()
        .await?;
    let still = and(doc! { "category": "active", "updated_at": { "$lt": ago(STILL_DAYS) } });
    let still_count = db.items().count_documents(still.clone()).await?;
    let still: Vec<WorkItem> = db
        .items()
        .find(still)
        .projection(light)
        .sort(doc! { "updated_at": 1 })
        .limit(6)
        .await?
        .try_collect()
        .await?;
    let item = |one: &WorkItem| {
        let state = projects
            .iter()
            .find(|p| p.id == one.project_id)
            .and_then(|p| p.states.iter().find(|s| s.id == one.state));
        json!({
            "project": key(one.project_id), "number": one.number, "type": one.kind, "title": one.title, "priority": one.priority, "state": state.map_or("", |s| s.name.as_str()), "category": one.category, "updated_at": iso(one.updated_at),
        })
    };

    let today = clock.today.to_string();
    let running = and(doc! { "start": { "$lte": &today }, "end": { "$gte": &today } });
    let running: Vec<Sprint> = db
        .sprints()
        .find(running)
        .sort(doc! { "end": 1 })
        .await?
        .try_collect()
        .await?;
    let sprint_ids: Vec<ObjectId> = running.iter().map(|one| one.id).collect();
    let sums = rows(db, ITEMS, vec![
        doc! { "$match": { "sprint_id": { "$in": sprint_ids } } },
        doc! { "$group": { "_id": "$sprint_id", "all": { "$sum": 1 }, "done": { "$sum": { "$cond": [{ "$eq": ["$category", "done"] }, 1, 0] } } } },
    ]).await?;
    let find = |all: &[Document], id: ObjectId, name: &str| {
        all.iter()
            .find(|row| row.get_object_id("_id") == Ok(id))
            .map_or(0, |row| whole(row, name))
    };
    let sprints: Vec<Value> = running.iter().map(|one| {
        json!({ "id": one.id.to_hex(), "project": key(one.project_id), "name": one.name, "goal": one.goal, "start": one.start, "end": one.end, "all": find(&sums, one.id, "all"), "done": find(&sums, one.id, "done") })
    }).collect();

    let who: Vec<ObjectId> = people
        .iter()
        .filter_map(|row| row.get_object_id("_id").ok())
        .collect();
    let faces: Vec<User> = db
        .users()
        .find(doc! { "_id": { "$in": who } })
        .await?
        .try_collect()
        .await?;
    let people: Vec<Value> = people.iter().filter_map(|row| {
        let user = faces.iter().find(|user| row.get_object_id("_id") == Ok(user.id))?;
        let project = row.get_object_id("project").map(key).unwrap_or_default();
        Some(json!({ "id": user.id.to_hex(), "name": user.name, "photo": user.photo_url(), "n": whole(row, "n"), "active": whole(row, "active"), "project": project }))
    }).collect();
    let by_project = |all: &[Document], names: &[&str]| -> Vec<Value> {
        all.iter()
            .filter_map(|row| {
                let mut one = json!({ "project": key(row.get_object_id("_id").ok()?) });
                for name in names {
                    one[*name] = whole(row, name).into();
                }
                Some(one)
            })
            .collect()
    };
    Ok(Json(json!({
        "projects": projects.iter().map(|one| json!({
            "key": one.key, "name": one.name, "all": find(&counts, one.id, "all"), "done": find(&counts, one.id, "done"), "active": find(&counts, one.id, "active"), "bugs": find(&counts, one.id, "bugs"),
        })).collect::<Vec<_>>(),
        "weeks": weeks(db, &ids, &clock).await?, "people": people, "sprints": sprints,
        "mine": { "count": my_count, "items": mine.iter().map(item).collect::<Vec<_>>() }, "still": { "count": still_count, "items": still.iter().map(item).collect::<Vec<_>>() },
        "runs": by_project(&runs, &["passed", "failed"]), "pulls": by_project(&pulls, &["n", "mine"]),
    })))
}
