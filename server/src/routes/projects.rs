use std::collections::HashMap;

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, doc, oid::ObjectId, to_bson, to_document};
use serde::{Deserialize, Serialize};

use super::{Body, Path, object_id, orgs::person_name, text};
use crate::{
    AppState, audit,
    auth::{Access, CurrentUser, org_for, project_access},
    db::{Db, ITEMS, NOTIFICATIONS, ORGS, Op, PROJECTS, PURGES},
    error::{ApiError, ApiResult, bad},
    live,
    models::{FieldDef, Member, OrgRole, Project, Role, StateDef, User},
    plans::has_room,
    workflow::{default_states, default_work_days},
};

const NOT_A_MEMBER: ApiError = ApiError::NotFound("That person is not in this project.");

#[derive(Serialize)]
pub struct ProjectSummary {
    key: String,
    name: String,
    description: String,
    role: Role,
}

#[derive(Serialize)]
pub struct ProjectView {
    #[serde(flatten)]
    summary: ProjectSummary,
    members: Vec<MemberView>,
    states: Vec<StateDef>,
    fields: Vec<FieldDef>,
    work_days: Vec<u8>,
    /// Send this back when changing states or fields.
    rev: i64,
}

#[derive(Serialize)]
struct MemberView {
    id: String,
    photo: Option<String>,
    name: String,
    email: String,
    role: Role,
    /// What they do in the organisation, such as "Developer".
    position: String,
}

#[derive(Deserialize)]
pub struct NewProject {
    key: String,
    name: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
pub struct ProjectPatch {
    name: Option<String>,
    description: Option<String>,
    work_days: Option<Vec<u8>>,
}

#[derive(Deserialize)]
pub struct NewMember {
    user_id: String,
    role: Role,
}

#[derive(Deserialize)]
pub struct RolePatch {
    role: Role,
}

fn summary(access: &Access, user: &User) -> ProjectSummary {
    let project = &access.project;
    ProjectSummary {
        key: project.key.clone(),
        name: project.name.clone(),
        description: project.description.clone(),
        role: access.role_of(user).unwrap_or(Role::Viewer),
    }
}

pub async fn view(db: &Db, access: &Access, user: &User) -> ApiResult<Json<ProjectView>> {
    let members = &access.project.members;
    let org = doc! { "_id": access.project.org_id };
    let org = db.orgs().find_one(org).await?;
    let positions = org.into_iter().flat_map(|org| org.members);
    let mut positions: HashMap<ObjectId, String> =
        positions.map(|m| (m.user_id, m.position)).collect();
    let ids: Vec<ObjectId> = members.iter().map(|m| m.user_id).collect();
    let users: Vec<User> = db
        .users()
        .find(doc! { "_id": { "$in": ids } })
        .await?
        .try_collect()
        .await?;
    let mut by_id: HashMap<ObjectId, User> = users.into_iter().map(|u| (u.id, u)).collect();
    let mut members: Vec<MemberView> = members
        .iter()
        .filter_map(|m| by_id.remove(&m.user_id).map(|u| (u, m.role)))
        .map(|(u, role)| MemberView {
            position: positions.remove(&u.id).unwrap_or_default(),
            id: u.id.to_hex(),
            photo: u.photo_url(),
            name: u.name,
            email: u.email,
            role,
        })
        .collect();
    members.sort_by_key(|m| m.name.to_lowercase());
    let project = &access.project;
    Ok(Json(ProjectView {
        summary: summary(access, user),
        members,
        states: project.states.clone(),
        fields: project.fields.clone(),
        work_days: project.work_days.clone(),
        rev: project.rev,
    }))
}

/// Projects the user can open: all of them for owners and admins of the organisation, and
/// for others the ones they were added to.
pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(org): Path<String>,
) -> ApiResult<Json<Vec<ProjectSummary>>> {
    let org = org_for(&state.db, &user, &org, OrgRole::Member).await?;
    let org_role = org.role_of(user.id).unwrap_or(OrgRole::Member);
    let mut filter = doc! { "org_id": org.id };
    if org_role < OrgRole::Admin {
        filter.insert("members.user_id", user.id);
    }
    let projects: Vec<Project> = state
        .db
        .projects()
        .find(filter)
        .sort(doc! { "name": 1 })
        .await?
        .try_collect()
        .await?;
    let views = projects
        .into_iter()
        .map(|project| summary(&Access { org_role, project }, &user));
    Ok(Json(views.collect()))
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(org): Path<String>,
    Body(input): Body<NewProject>,
) -> ApiResult<(StatusCode, Json<ProjectView>)> {
    let db = &state.db;
    let org = org_for(db, &user, &org, OrgRole::Admin).await?;
    let key = input.key.trim().to_uppercase();
    let valid = (2..=10).contains(&key.len())
        && key.starts_with(|c: char| c.is_ascii_uppercase())
        && key
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    if !valid {
        return Err(bad(
            "Key must be 2 to 10 letters or digits and start with a letter.",
        ));
    }
    let project = Project {
        id: ObjectId::new(),
        org_id: org.id,
        key,
        name: text(&input.name, "Name", 1, 80)?,
        description: text(&input.description, "Description", 0, 500)?,
        members: vec![Member {
            user_id: user.id,
            role: Role::Admin,
        }],
        states: default_states(),
        fields: vec![],
        work_days: default_work_days(),
        rev: 1,
        settling: None,
        created_at: DateTime::now(),
    };
    let same_key = doc! { "org_id": org.id, "key": &project.key };
    if db.projects().find_one(same_key).await?.is_some() {
        return Err(ApiError::Conflict(format!(
            "The key {} is already taken.",
            project.key
        )));
    }

    let limit = org.plan.limits().projects;
    if !has_room(limit, org.project_count) {
        let max = limit.unwrap_or_default();
        return Err(ApiError::PlanLimit(format!(
            "This organisation's plan is for up to {max} projects."
        )));
    }
    // Counting and creating succeed or fail together, and only while there is still room.
    let mut room = doc! { "_id": org.id, "plan": org.plan.as_str() };
    if let Some(max) = limit {
        room.insert("project_count", doc! { "$lt": max });
    }
    db.write_all(&[
        Op::UpdateOne(ORGS, room, doc! { "$inc": { "project_count": 1_i64 } }),
        Op::Insert(PROJECTS, to_document(&project)?),
        audit::note(org.id, &user, "project.created", &project.key),
        live::project_changed(org.id, project.id),
    ])
    .await?;
    let access = Access {
        org_role: OrgRole::Admin,
        project,
    };
    Ok((StatusCode::CREATED, view(db, &access, &user).await?))
}

pub async fn show(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
) -> ApiResult<Json<ProjectView>> {
    let access = project_access(&state.db, &user, &org, &key, Role::Viewer).await?;
    view(&state.db, &access, &user).await
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<ProjectPatch>,
) -> ApiResult<Json<ProjectView>> {
    let mut access = project_access(&state.db, &user, &org, &key, Role::Admin).await?;
    let project = &mut access.project;
    if let Some(name) = input.name {
        project.name = text(&name, "Name", 1, 80)?;
    }
    if let Some(description) = input.description {
        project.description = text(&description, "Description", 0, 500)?;
    }
    if let Some(mut days) = input.work_days {
        days.sort_unstable();
        days.dedup();
        if days.is_empty() || days.iter().any(|day| !(1..=7).contains(day)) {
            return Err(bad("Choose at least one working day."));
        }
        project.work_days = days;
    }
    let set = doc! {
        "name": &project.name,
        "description": &project.description,
        "work_days": to_bson(&project.work_days)?,
    };
    state
        .db
        .write_all(&[
            Op::UpdateOne(PROJECTS, doc! { "_id": project.id }, doc! { "$set": set }),
            live::project_changed(project.org_id, project.id),
        ])
        .await?;
    view(&state.db, &access, &user).await
}

/// Deletes a project and everything in it.
pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let access = project_access(&state.db, &user, &org, &key, Role::Admin).await?;
    let id = access.project.id;
    // Once this is saved nobody can reach the project. The note in `purges` makes sure its
    // contents go too, even if the server stops halfway.
    state
        .db
        .write_all(&[
            Op::DeleteOne(PROJECTS, doc! { "_id": id }),
            Op::UpdateOne(
                ORGS,
                doc! { "_id": access.project.org_id },
                doc! { "$inc": { "project_count": -1_i64 } },
            ),
            Op::Insert(PURGES, doc! { "_id": id }),
            audit::note(
                access.project.org_id,
                &user,
                "project.deleted",
                &access.project.key,
            ),
            live::project_changed(access.project.org_id, id),
        ])
        .await?;
    // In a task of its own, so that a dropped connection does not cut it short.
    let (db, git) = (state.db.clone(), state.git.clone());
    let purge = tokio::spawn(async move { db.purge_project(&git, id).await });
    if let Ok(Err(error)) = purge.await {
        tracing::error!(
            ?error,
            "purging a project will be tried again at the next start"
        );
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Adds someone from the organisation to the project.
pub async fn add_member(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<NewMember>,
) -> ApiResult<Json<ProjectView>> {
    let db = &state.db;
    let access = project_access(db, &user, &org, &key, Role::Admin).await?;
    let new = object_id(&input.user_id, "Person")?;
    if org_for(db, &user, &org, OrgRole::Member)
        .await?
        .role_of(new)
        .is_none()
    {
        return Err(bad("They need to be in the organisation first."));
    }
    if access.project.members.iter().any(|m| m.user_id == new) {
        return Err(ApiError::Conflict(
            "They are already in this project.".into(),
        ));
    }
    let mut members = access.project.members.clone();
    members.push(Member {
        user_id: new,
        role: input.role,
    });
    save_members(db, access, members, None, &user).await
}

pub async fn change_role(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, member)): Path<(String, String, String)>,
    Body(input): Body<RolePatch>,
) -> ApiResult<Json<ProjectView>> {
    let access = project_access(&state.db, &user, &org, &key, Role::Admin).await?;
    let member = object_id(&member, "Member")?;
    let mut members = access.project.members.clone();
    members
        .iter_mut()
        .find(|m| m.user_id == member)
        .ok_or(NOT_A_MEMBER)?
        .role = input.role;
    save_members(&state.db, access, members, None, &user).await
}

pub async fn remove_member(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, member)): Path<(String, String, String)>,
) -> ApiResult<Json<ProjectView>> {
    let access = project_access(&state.db, &user, &org, &key, Role::Admin).await?;
    let member = object_id(&member, "Member")?;
    let mut members = access.project.members.clone();
    members.retain(|m| m.user_id != member);
    if members.len() == access.project.members.len() {
        return Err(NOT_A_MEMBER);
    }
    save_members(&state.db, access, members, Some(member), &user).await
}

/// Replaces the member list only if nobody else changed it since it was read. A project may
/// end up without an admin of its own: the organisation always has an owner, who can step in.
async fn save_members(
    db: &Db,
    mut access: Access,
    members: Vec<Member>,
    removed: Option<ObjectId>,
    user: &User,
) -> ApiResult<Json<ProjectView>> {
    let project = &mut access.project;
    let filter = doc! { "_id": project.id, "members": to_bson(&project.members)? };
    let update = doc! { "$set": { "members": to_bson(&members)? } };
    let mut ops = vec![
        Op::UpdateOne(PROJECTS, filter, update),
        live::project_changed(project.org_id, project.id),
    ];
    if let Some(removed) = removed {
        let target = format!("{} from {}", person_name(db, removed).await?, project.key);
        ops.push(audit::note(project.org_id, user, "project.removed", target));
    }
    for member in members.iter().filter(|m| {
        !project
            .members
            .iter()
            .any(|old| old.user_id == m.user_id && old.role == m.role)
    }) {
        let (name, role) = (
            person_name(db, member.user_id).await?,
            to_bson(&member.role)?,
        );
        let target = format!(
            "{name} in {} as {}",
            project.key,
            role.as_str().unwrap_or_default()
        );
        ops.push(audit::note(project.org_id, user, "project.access", target));
    }
    if let Some(removed) = removed {
        ops.push(Op::UpdateMany(
            ITEMS,
            doc! { "project_id": project.id, "assignee_id": removed },
            doc! { "$set": { "assignee_id": null }, "$inc": { "rev": 1_i64 } },
        ));
        let theirs = doc! { "project_id": project.id, "user_id": removed };
        ops.push(Op::DeleteMany(NOTIFICATIONS, theirs));
    }
    db.write_all(&ops).await?;
    project.members = members;
    view(db, &access, user).await
}
