//! Saved queries, and running one.

use axum::{Json, extract::State, http::StatusCode};
use chrono::NaiveDate;
use futures_util::TryStreamExt;
use mongodb::bson::{Bson, Document, doc, oid::ObjectId, to_document};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Body, Path, cut_page,
    items::{ItemPage, item_page},
    object_id, text, zone_error,
};
use crate::{
    AppState,
    auth::{CurrentUser, project_access, project_for},
    db::{Db, Op, QUERIES},
    error::{ApiError, ApiResult, bad},
    live,
    models::{Project, Role, SavedQuery, Sprint, User, WorkItem},
    query::{Definition, Now, order},
};

const MAX_PER_PROJECT: u64 = 200;
const MISSING: ApiError = ApiError::NotFound("Query not found.");

#[derive(Serialize)]
pub struct QueryView {
    id: String,
    name: String,
    shared: bool,
    owner_id: String,
    owner_name: String,
    definition: Definition,
}

impl From<SavedQuery> for QueryView {
    fn from(q: SavedQuery) -> Self {
        Self {
            id: q.id.to_hex(),
            name: q.name,
            shared: q.shared,
            owner_id: q.owner_id.to_hex(),
            owner_name: q.owner_name,
            definition: q.definition,
        }
    }
}

#[derive(Deserialize)]
pub struct QueryInput {
    name: String,
    #[serde(default)]
    shared: bool,
    definition: Definition,
}

/// What the person's clock says, which a query may refer to.
#[derive(Deserialize)]
pub struct Clock {
    today: NaiveDate,
    #[serde(default = "utc")]
    tz: String,
}

fn utc() -> String {
    "UTC".into()
}

#[derive(Deserialize)]
pub struct Run {
    pub definition: Definition,
    #[serde(flatten)]
    pub clock: Clock,
    after: Option<String>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
pub struct Breakdown {
    definition: Definition,
    #[serde(flatten)]
    clock: Clock,
    /// Field whose values the items are counted by.
    by: String,
}

#[derive(Serialize)]
pub struct Group {
    /// An id or word; null for items without a value.
    value: Value,
    items: i64,
    points: f64,
}

pub async fn now(db: &Db, project: &Project, user: &User, clock: Clock) -> ApiResult<Now> {
    let today = clock.today.format("%Y-%m-%d").to_string();
    let current: Vec<Sprint> = db
        .sprints()
        .find(doc! {
            "project_id": project.id, "start": { "$lte": &today }, "end": { "$gte": &today },
        })
        .await?
        .try_collect()
        .await?;
    Ok(Now {
        user_id: user.id,
        today: clock.today,
        zone: clock.tz,
        current_sprints: current.iter().map(|s| s.id).collect(),
    })
}

/// Checks a definition before it is saved, with a stand-in for the clock.
fn check(definition: &Definition, project: &Project, user: &User) -> ApiResult<()> {
    let now = Now {
        user_id: user.id,
        today: NaiveDate::default(),
        zone: utc(),
        current_sprints: vec![],
    };
    definition.check(project, &now)
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
) -> ApiResult<Json<Vec<QueryView>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let visible = doc! {
        "project_id": project.id, "$or": [{ "shared": true }, { "owner_id": user.id }],
    };
    let queries: Vec<SavedQuery> = state
        .db
        .queries()
        .find(visible)
        .sort(doc! { "name": 1 })
        .await?
        .try_collect()
        .await?;
    Ok(Json(queries.into_iter().map(Into::into).collect()))
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<QueryInput>,
) -> ApiResult<(StatusCode, Json<QueryView>)> {
    let db = &state.db;
    // Anyone may keep queries for themselves; sharing one takes the right to edit.
    let needed = if input.shared {
        Role::Member
    } else {
        Role::Viewer
    };
    let project = project_for(db, &user, &org, &key, needed).await?;
    check(&input.definition, &project, &user)?;
    let count = db
        .queries()
        .count_documents(doc! { "project_id": project.id })
        .await?;
    if count >= MAX_PER_PROJECT {
        return Err(bad(format!(
            "A project can have at most {MAX_PER_PROJECT} saved queries."
        )));
    }
    let query = SavedQuery {
        id: ObjectId::new(),
        project_id: project.id,
        owner_id: user.id,
        owner_name: user.name.clone(),
        name: text(&input.name, "Name", 1, 80)?,
        shared: input.shared,
        definition: input.definition,
    };
    db.write_all(&[
        Op::Insert(QUERIES, to_document(&query)?),
        live::queries_changed(project.id),
    ])
    .await?;
    Ok((StatusCode::CREATED, Json(query.into())))
}

/// Finds a query the person may change: their own, or a shared one if they run the project.
async fn changeable(
    db: &Db,
    user: &User,
    org: &str,
    key: &str,
    id: &str,
) -> ApiResult<(Project, Role, SavedQuery)> {
    let access = project_access(db, user, org, key, Role::Viewer).await?;
    let role = access.role_of(user).unwrap_or(Role::Viewer);
    let project = access.project;
    let filter = doc! {
        "_id": object_id(id, "Query")?,
        "project_id": project.id,
        "$or": [{ "shared": true }, { "owner_id": user.id }],
    };
    let query = db.queries().find_one(filter).await?.ok_or(MISSING)?;
    if query.owner_id != user.id && role < Role::Admin {
        return Err(ApiError::Forbidden(
            "Only its owner or an admin can change this query.",
        ));
    }
    Ok((project, role, query))
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
    Body(input): Body<QueryInput>,
) -> ApiResult<Json<QueryView>> {
    let db = &state.db;
    let (project, role, mut query) = changeable(db, &user, &org, &key, &id).await?;
    if input.shared && role < Role::Member {
        return Err(ApiError::Forbidden(
            "Your role in this project does not allow sharing.",
        ));
    }
    check(&input.definition, &project, &user)?;
    query.name = text(&input.name, "Name", 1, 80)?;
    query.shared = input.shared;
    query.definition = input.definition;
    let mut set = to_document(&query)?;
    set.remove("_id");
    db.write_all(&[
        Op::UpdateOne(QUERIES, doc! { "_id": query.id }, doc! { "$set": set }),
        live::queries_changed(project.id),
    ])
    .await?;
    Ok(Json(query.into()))
}

pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    let (project, _, query) = changeable(&state.db, &user, &org, &key, &id).await?;
    state
        .db
        .write_all(&[
            Op::DeleteOne(QUERIES, doc! { "_id": query.id }),
            live::queries_changed(project.id),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Runs a definition, saved or not. Pages follow on by the value sorted on and the item's
/// number, so nothing is skipped when items change in between.
pub async fn run(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<Run>,
) -> ApiResult<Json<ItemPage>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Viewer).await?;
    let now = now(db, &project, &user, input.clock).await?;
    let filter = input.definition.filter(&project, &now)?;
    let (path, direction) = input.definition.sort_path(&project)?;
    let limit = input.limit.unwrap_or(50).clamp(1, 100);

    let mut page = filter.clone();
    if let Some(after) = &input.after {
        let (value, number) = parse_cursor(after).ok_or_else(|| bad("Page is not valid."))?;
        let past = if direction > 0 { "$gt" } else { "$lt" };
        let sorted = doc! { "$ifNull": [format!("${path}"), null] };
        let value = doc! { "$literal": value };
        // Compares the way sorting does, across kinds of values and with empty ones first.
        let beyond = doc! { "$expr": { "$or": [
            { past: [&sorted, &value] },
            { "$and": [{ "$eq": [&sorted, &value] }, { "$gt": ["$number", number] }] },
        ] } };
        page = doc! { "$and": [page, beyond] };
    }
    let found = async {
        db.items()
            .find(page)
            .projection(doc! { "description": 0 })
            .sort(order(&path, direction))
            .limit(i64::from(limit) + 1)
            .await?
            .try_collect::<Vec<WorkItem>>()
            .await
    };
    let mut items = found.await.map_err(zone_error)?;
    let next = cut_page(&mut items, limit as usize, |item| cursor(item, &path));
    let totals = input.after.is_none().then_some(filter);
    Ok(Json(item_page(db, &project, items, next, totals).await?))
}

fn cursor(item: &WorkItem, path: &str) -> String {
    let value = match path.strip_prefix("fields.") {
        Some(id) => item.fields.get(id).cloned(),
        None => to_document(item)
            .ok()
            .and_then(|item| item.get(path).cloned()),
    };
    let value = value.unwrap_or(Bson::Null).into_canonical_extjson();
    serde_json::json!([value, item.number]).to_string()
}

fn parse_cursor(text: &str) -> Option<(Bson, i64)> {
    let (value, number): (Value, i64) = serde_json::from_str(text).ok()?;
    let value = Bson::try_from(value).ok()?;
    // Only plain values: anything built from operators has no place here.
    let plain = matches!(
        value,
        Bson::Null
            | Bson::String(_)
            | Bson::Double(_)
            | Bson::Int32(_)
            | Bson::Int64(_)
            | Bson::DateTime(_)
    );
    plain.then_some((value, number))
}

/// Counts the items of a definition by the values of one field, most first.
pub async fn breakdown(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<Breakdown>,
) -> ApiResult<Json<Vec<Group>>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Viewer).await?;
    let path = match input.by.as_str() {
        "state" | "type" | "priority" | "tags" => input.by.clone(),
        "assignee" => "assignee_id".into(),
        "sprint" => "sprint_id".into(),
        other => {
            let id = other.strip_prefix("field:").unwrap_or_default();
            let known = project.fields.iter().any(|f| f.id == id);
            known
                .then(|| format!("fields.{id}"))
                .ok_or_else(|| bad("Unknown field."))?
        }
    };
    let now = now(db, &project, &user, input.clock).await?;
    let mut steps = vec![doc! { "$match": input.definition.filter(&project, &now)? }];
    if path == "tags" {
        steps.push(doc! { "$unwind": { "path": "$tags", "preserveNullAndEmptyArrays": true } });
    }
    steps.extend([
        doc! { "$group": {
            "_id": { "$ifNull": [format!("${path}"), null] },
            "items": { "$sum": 1_i64 },
            "points": { "$sum": { "$ifNull": ["$points", 0.0] } },
        } },
        doc! { "$sort": { "items": -1, "_id": 1 } },
        doc! { "$limit": 50 },
    ]);
    let rows = async {
        db.items()
            .aggregate(steps)
            .await?
            .try_collect::<Vec<Document>>()
            .await
    };
    let rows = rows.await.map_err(zone_error)?;
    let groups = rows.into_iter().map(|row| Group {
        value: match row.get("_id") {
            Some(Bson::ObjectId(id)) => id.to_hex().into(),
            Some(value) => value.clone().into_relaxed_extjson(),
            None => Value::Null,
        },
        items: row.get_i64("items").unwrap_or(0),
        points: row.get_f64("points").unwrap_or(0.0),
    });
    Ok(Json(groups.collect()))
}
