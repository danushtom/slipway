//! Dashboards are pages of widgets. A widget only says what to show; the numbers come from
//! the same addresses as everywhere else, with the access of whoever is looking.

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{Document, doc, oid::ObjectId, to_document};
use serde::{Deserialize, Serialize};

use super::{Body, Path, object_id, text};
use crate::{
    AppState,
    auth::{CurrentUser, project_for},
    db::{DASHBOARDS, Op, stale},
    error::{ApiError, ApiResult, bad},
    live,
    models::{Dashboard, Role, Widget, WidgetKind},
};

const MAX_PER_PROJECT: u64 = 20;
const MAX_WIDGETS: usize = 30;
const MISSING: ApiError = ApiError::NotFound("Dashboard not found.");

#[derive(Serialize)]
pub struct DashboardView {
    id: String,
    name: String,
    widgets: Vec<Widget>,
    rev: i64,
}

impl From<Dashboard> for DashboardView {
    fn from(d: Dashboard) -> Self {
        Self {
            id: d.id.to_hex(),
            name: d.name,
            widgets: d.widgets,
            rev: d.rev,
        }
    }
}

#[derive(Deserialize)]
pub struct DashboardInput {
    name: String,
    #[serde(default)]
    widgets: Vec<Widget>,
    /// Revision the change started from. Not needed for a new dashboard.
    #[serde(default)]
    rev: i64,
}

fn check(input: DashboardInput) -> ApiResult<(String, Vec<Widget>, i64)> {
    let mut widgets = input.widgets;
    if widgets.len() > MAX_WIDGETS {
        return Err(bad(format!(
            "A dashboard can have at most {MAX_WIDGETS} widgets."
        )));
    }
    for widget in &mut widgets {
        widget.title = text(&widget.title, "Title", 1, 80)?;
        if let Some(query) = &widget.query_id {
            object_id(query, "Query")?;
        }
        if widget.kind == WidgetKind::Breakdown && widget.by.is_none() {
            return Err(bad("Choose what the chart should count by."));
        }
        if widget.id.is_empty() || widget.id.starts_with("new-") {
            widget.id = ObjectId::new().to_hex();
        }
    }
    Ok((text(&input.name, "Name", 1, 80)?, widgets, input.rev))
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
) -> ApiResult<Json<Vec<DashboardView>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let found: Vec<Dashboard> = state
        .db
        .dashboards()
        .find(doc! { "project_id": project.id })
        .sort(doc! { "_id": 1 })
        .await?
        .try_collect()
        .await?;
    Ok(Json(found.into_iter().map(Into::into).collect()))
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<DashboardInput>,
) -> ApiResult<(StatusCode, Json<DashboardView>)> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let (name, widgets, _) = check(input)?;
    let count = db
        .dashboards()
        .count_documents(doc! { "project_id": project.id })
        .await?;
    if count >= MAX_PER_PROJECT {
        return Err(bad(format!(
            "A project can have at most {MAX_PER_PROJECT} dashboards."
        )));
    }
    let dashboard = Dashboard {
        id: ObjectId::new(),
        project_id: project.id,
        name,
        widgets,
        rev: 1,
    };
    db.write_all(&[
        Op::Insert(DASHBOARDS, to_document(&dashboard)?),
        live::dashboards_changed(project.id),
    ])
    .await?;
    Ok((StatusCode::CREATED, Json(dashboard.into())))
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
    Body(input): Body<DashboardInput>,
) -> ApiResult<Json<DashboardView>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let (name, widgets, rev) = check(input)?;
    let filter = doc! { "_id": object_id(&id, "Dashboard")?, "project_id": project.id };
    let mut dashboard = db.dashboards().find_one(filter).await?.ok_or(MISSING)?;
    if dashboard.rev != rev {
        return Err(stale());
    }
    let list = widgets
        .iter()
        .map(to_document)
        .collect::<Result<Vec<Document>, _>>()?;
    db.write_all(&[
        Op::UpdateOne(
            DASHBOARDS,
            doc! { "_id": dashboard.id, "rev": rev },
            doc! { "$set": { "name": &name, "widgets": list }, "$inc": { "rev": 1_i64 } },
        ),
        live::dashboards_changed(project.id),
    ])
    .await?;
    dashboard.name = name;
    dashboard.widgets = widgets;
    dashboard.rev += 1;
    Ok(Json(dashboard.into()))
}

pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let filter = doc! { "_id": object_id(&id, "Dashboard")?, "project_id": project.id };
    if db.dashboards().find_one(filter.clone()).await?.is_none() {
        return Err(MISSING);
    }
    db.write_all(&[
        Op::DeleteOne(DASHBOARDS, filter),
        live::dashboards_changed(project.id),
    ])
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
