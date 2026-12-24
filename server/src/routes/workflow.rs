//! Changing a project's states and fields.

use std::collections::HashMap;

use axum::{Json, extract::State};
use mongodb::bson::{Document, doc, to_document};
use serde::Deserialize;

use super::{
    Body, Path,
    projects::{ProjectView, view},
};
use crate::{
    AppState,
    auth::{CurrentUser, project_access},
    db::{ITEMS, Op, PROJECTS, stale},
    error::{ApiResult, bad},
    live,
    models::{FieldDef, Role, Settling, StateDef},
    workflow::{check_fields, check_states, settle_soon},
};

#[derive(Deserialize)]
pub struct NewStates {
    rev: i64,
    states: Vec<StateDef>,
    /// For each removed state, the one its items go to.
    #[serde(default)]
    moved: HashMap<String, String>,
}

#[derive(Deserialize)]
pub struct NewFields {
    rev: i64,
    fields: Vec<FieldDef>,
}

pub async fn set_states(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<NewStates>,
) -> ApiResult<Json<ProjectView>> {
    let db = &state.db;
    let mut access = project_access(db, &user, &org, &key, Role::Admin).await?;
    let project = &mut access.project;
    if project.rev != input.rev {
        return Err(stale());
    }
    let mut moved = input.moved;
    let states = check_states(&project.states, input.states, &mut moved)?;
    for old in &project.states {
        if states.iter().any(|s| s.id == old.id) || moved.contains_key(&old.id) {
            continue;
        }
        let filter = doc! { "project_id": project.id, "state": &old.id };
        if db.items().find_one(filter).await?.is_some() {
            return Err(bad(format!(
                "Choose where the items in {} should go.",
                old.name
            )));
        }
    }

    let plan = Settling {
        moved,
        names: project
            .states
            .iter()
            .map(|s| (s.id.clone(), s.name.clone()))
            .collect(),
        actor_id: user.id,
        actor_name: user.name.clone(),
    };
    let set = doc! {
        "states": states.iter().map(to_document).collect::<Result<Vec<Document>, _>>()?,
        // Kept until every item is in line, so that a stopped server can carry on.
        "settling": to_document(&plan)?,
    };
    db.write_all(&[
        Op::UpdateOne(
            PROJECTS,
            doc! { "_id": project.id, "rev": project.rev },
            doc! { "$set": set, "$inc": { "rev": 1_i64 } },
        ),
        live::project_changed(project.org_id, project.id),
    ])
    .await?;
    project.states = states;
    project.rev += 1;
    settle_soon(db.clone(), project.id, plan).await?;
    view(db, &access, &user).await
}

pub async fn set_fields(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<NewFields>,
) -> ApiResult<Json<ProjectView>> {
    let db = &state.db;
    let mut access = project_access(db, &user, &org, &key, Role::Admin).await?;
    let project = &mut access.project;
    if project.rev != input.rev {
        return Err(stale());
    }
    let fields = check_fields(&project.fields, input.fields)?;
    let removed: Vec<String> = project
        .fields
        .iter()
        .filter(|old| !fields.iter().any(|f| f.id == old.id))
        .map(|old| format!("fields.{}", old.id))
        .collect();
    let list = fields
        .iter()
        .map(to_document)
        .collect::<Result<Vec<Document>, _>>()?;
    let mut ops = vec![
        Op::UpdateOne(
            PROJECTS,
            doc! { "_id": project.id, "rev": project.rev },
            doc! { "$set": { "fields": list }, "$inc": { "rev": 1_i64 } },
        ),
        live::project_changed(project.org_id, project.id),
        live::items_changed(project.id),
    ];
    for path in removed {
        ops.push(Op::UpdateMany(
            ITEMS,
            doc! { "project_id": project.id, &path: { "$exists": true } },
            doc! { "$unset": { &path: "" } },
        ));
    }
    db.write_all(&ops).await?;
    project.fields = fields;
    project.rev += 1;
    view(db, &access, &user).await
}
