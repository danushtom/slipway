use std::collections::HashMap;

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc, oid::ObjectId, to_bson, to_document};
use serde::{Deserialize, Serialize};

use super::{Body, Path, iso, object_id, text};
use crate::{
    AppState, audit,
    auth::{CurrentUser, org_for},
    db::{AUDIT, Db, INVITATIONS, ITEMS, NOTIFICATIONS, ORGS, Op, PROJECTS, RUNNERS},
    error::{ApiError, ApiResult, bad},
    hosted, live,
    models::{Org, OrgMember, OrgRole, Project, User},
    plans::{Limits, Plan, megabytes},
};

const ORGS_PER_USER: u32 = 10;
/// Characters in what someone does.
pub const MAX_POSITION: usize = 60;
const NOT_A_MEMBER: ApiError = ApiError::NotFound("That person is not in this organisation.");

#[derive(Serialize)]
pub struct OrgSummary {
    slug: String,
    name: String,
    role: OrgRole,
    plan: Plan,
}

#[derive(Serialize)]
pub struct OrgView {
    #[serde(flatten)]
    summary: OrgSummary,
    created_at: String,
    members: Vec<OrgMemberView>,
    project_count: i64,
    storage_bytes: i64,
    plans: Vec<PlanView>,
    /// How it stands with the build machines of this server, if there are any.
    build_machines: Option<hosted::Standing>,
    /// Whether owners can switch plan themselves.
    plan_changes: bool,
}

#[derive(Serialize)]
struct OrgMemberView {
    id: String,
    photo: Option<String>,
    name: String,
    email: String,
    role: OrgRole,
    position: String,
}

#[derive(Serialize)]
struct PlanView {
    id: Plan,
    #[serde(flatten)]
    limits: Limits,
}

#[derive(Deserialize)]
pub struct NewOrg {
    name: String,
    slug: String,
}

#[derive(Deserialize)]
pub struct OrgPatch {
    name: String,
}

#[derive(Deserialize)]
pub struct MemberPatch {
    role: Option<OrgRole>,
    /// What they do, such as "Developer".
    position: Option<String>,
}

#[derive(Deserialize)]
pub struct PlanPatch {
    plan: Plan,
}

fn summary(org: &Org, user: &User) -> OrgSummary {
    OrgSummary {
        slug: org.slug.clone(),
        name: org.name.clone(),
        role: org.role_of(user.id).unwrap_or(OrgRole::Member),
        plan: org.plan,
    }
}

async fn view(state: &AppState, org: &Org, user: &User) -> ApiResult<Json<OrgView>> {
    let ids: Vec<ObjectId> = org.members.iter().map(|m| m.user_id).collect();
    let users: Vec<User> = state
        .db
        .users()
        .find(doc! { "_id": { "$in": ids } })
        .await?
        .try_collect()
        .await?;
    let theirs: HashMap<ObjectId, &OrgMember> =
        org.members.iter().map(|m| (m.user_id, m)).collect();
    let mut members: Vec<OrgMemberView> = users
        .into_iter()
        .filter_map(|u| theirs.get(&u.id).map(|member| (u, *member)))
        .map(|(u, member)| OrgMemberView {
            id: u.id.to_hex(),
            photo: u.photo_url(),
            name: u.name,
            email: u.email,
            role: member.role,
            position: member.position.clone(),
        })
        .collect();
    members.sort_by_key(|m| m.name.to_lowercase());
    Ok(Json(OrgView {
        summary: summary(org, user),
        created_at: iso(org.created_at),
        members,
        project_count: org.project_count,
        storage_bytes: org.storage_bytes,
        build_machines: hosted::standing(&state.db, org).await?,
        plans: Plan::ALL
            .map(|id| PlanView {
                id,
                limits: id.limits(),
            })
            .into(),
        plan_changes: state.plan_changes,
    }))
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
) -> ApiResult<Json<Vec<OrgSummary>>> {
    let orgs: Vec<Org> = state
        .db
        .orgs()
        .find(doc! { "members.user_id": user.id })
        .sort(doc! { "name": 1 })
        .await?
        .try_collect()
        .await?;
    Ok(Json(orgs.iter().map(|org| summary(org, &user)).collect()))
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Body(input): Body<NewOrg>,
) -> ApiResult<(StatusCode, Json<OrgView>)> {
    let slug = input.slug.trim().to_lowercase();
    let valid = (2..=40).contains(&slug.len())
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !slug.starts_with('-')
        && !slug.ends_with('-');
    if !valid {
        return Err(bad(
            "The address must be 2 to 40 lowercase letters, digits or hyphens.",
        ));
    }
    let org = Org {
        id: ObjectId::new(),
        slug,
        name: text(&input.name, "Name", 1, 80)?,
        plan: Plan::Free,
        members: vec![OrgMember {
            user_id: user.id,
            role: OrgRole::Owner,
            position: String::new(),
        }],
        project_count: 0,
        storage_bytes: 0,
        own_machines_only: false,
        ai: crate::ai::settings_at_first(),
        created_at: DateTime::now(),
    };
    state
        .limiter
        .hit(&format!("new organisation {}", user.id), ORGS_PER_USER)?;
    state
        .db
        .orgs()
        .insert_one(&org)
        .await
        .map_err(|e| match e.into() {
            ApiError::Conflict(_) => {
                ApiError::Conflict(format!("The address {} is already taken.", org.slug))
            }
            other => other,
        })?;
    Ok((StatusCode::CREATED, view(&state, &org, &user).await?))
}

pub async fn show(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
) -> ApiResult<Json<OrgView>> {
    let org = org_for(&state.db, &user, &slug, OrgRole::Member).await?;
    view(&state, &org, &user).await
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
    Body(input): Body<OrgPatch>,
) -> ApiResult<Json<OrgView>> {
    let mut org = org_for(&state.db, &user, &slug, OrgRole::Admin).await?;
    org.name = text(&input.name, "Name", 1, 80)?;
    let set = doc! { "$set": { "name": &org.name } };
    state
        .db
        .write_all(&[
            Op::UpdateOne(ORGS, doc! { "_id": org.id }, set),
            audit::note(org.id, &user, "org.renamed", &org.name),
            live::org_changed(org.id),
        ])
        .await?;
    view(&state, &org, &user).await
}

/// Deletes an organisation. Its projects have to go first, each on purpose.
pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
) -> ApiResult<StatusCode> {
    let org = org_for(&state.db, &user, &slug, OrgRole::Owner).await?;
    if org.project_count > 0 {
        return Err(bad("Delete the organisation's projects first."));
    }
    state
        .db
        .write_all(&[
            Op::DeleteOne(ORGS, doc! { "_id": org.id, "project_count": 0 }),
            Op::DeleteMany(RUNNERS, doc! { "org_id": org.id }),
            Op::DeleteMany(AUDIT, doc! { "org_id": org.id }),
            Op::DeleteMany(INVITATIONS, doc! { "org_id": org.id }),
            Op::DeleteMany(crate::ai::CHATS, doc! { "org_id": org.id }),
            Op::DeleteMany(crate::ai::USE, doc! { "org_id": org.id }),
            live::org_changed(org.id),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Changes what someone may do, which takes an admin, or what they are, which they can also
/// say themselves.
pub async fn change_member(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((slug, member)): Path<(String, String)>,
    Body(input): Body<MemberPatch>,
) -> ApiResult<Json<OrgView>> {
    let member = object_id(&member, "Member")?;
    let needed = if input.role.is_none() && member == user.id {
        OrgRole::Member
    } else {
        OrgRole::Admin
    };
    let mut org = org_for(&state.db, &user, &slug, needed).await?;
    let current = org.role_of(member).ok_or(NOT_A_MEMBER)?;
    let is_owner = org.role_of(user.id) == Some(OrgRole::Owner);
    if let Some(role) = input.role
        && (current == OrgRole::Owner || role == OrgRole::Owner)
        && !is_owner
    {
        return Err(ApiError::Forbidden(
            "Only an owner can add or change owners.",
        ));
    }
    let position = input
        .position
        .map(|p| text(&p, "Position", 0, MAX_POSITION));
    let position = position.transpose()?;
    let old = org.members.clone();
    for m in org.members.iter_mut().filter(|m| m.user_id == member) {
        m.role = input.role.unwrap_or(m.role);
        m.position = position.clone().unwrap_or_else(|| m.position.clone());
    }
    let (filter, update) = replace_members(&org, &old)?;
    let name = person_name(&state.db, member).await?;
    let mut ops = vec![
        Op::UpdateOne(ORGS, filter, update),
        live::org_changed(org.id),
    ];
    if let Some(role) = input.role {
        let role = to_bson(&role)?;
        let target = format!("{name} to {}", role.as_str().unwrap_or_default());
        ops.push(audit::note(org.id, &user, "member.role", target));
    }
    if let Some(position) = position {
        let position = if position.is_empty() {
            "nothing"
        } else {
            &position
        };
        let target = format!("{name} to {position}");
        ops.push(audit::note(org.id, &user, "member.position", target));
    }
    state.db.write_all(&ops).await?;
    view(&state, &org, &user).await
}

/// Removes someone, or lets them leave. They lose every project in the organisation, and
/// items assigned to them there become unassigned.
pub async fn remove_member(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((slug, member)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let member = object_id(&member, "Member")?;
    let leaving = member == user.id;
    let needed = if leaving {
        OrgRole::Member
    } else {
        OrgRole::Admin
    };
    let db = &state.db;
    let org = org_for(db, &user, &slug, needed).await?;
    let role = org.role_of(member).ok_or(NOT_A_MEMBER)?;
    if role == OrgRole::Owner && org.role_of(user.id) != Some(OrgRole::Owner) {
        return Err(ApiError::Forbidden("Only an owner can remove an owner."));
    }
    let mut ops = parting_ops(db, &org, member).await?;
    ops.push(audit::note(
        org.id,
        &user,
        "member.removed",
        person_name(db, member).await?,
    ));
    db.write_all(&ops).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Takes someone out of an organisation, its projects and what is assigned to them there.
pub async fn parting_ops(db: &Db, org: &Org, member: ObjectId) -> ApiResult<Vec<Op>> {
    let mut left = org.clone();
    left.members.retain(|m| m.user_id != member);
    let (filter, update) = replace_members(&left, &org.members)?;

    let theirs = doc! { "org_id": org.id, "members.user_id": member };
    let projects: Vec<Project> = db
        .projects()
        .find(theirs.clone())
        .await?
        .try_collect()
        .await?;
    let ids: Vec<ObjectId> = projects.iter().map(|p| p.id).collect();
    Ok(vec![
        Op::UpdateOne(ORGS, filter, update),
        Op::DeleteMany(NOTIFICATIONS, doc! { "org_id": org.id, "user_id": member }),
        live::org_changed(org.id),
        Op::UpdateMany(
            PROJECTS,
            theirs,
            doc! { "$pull": { "members": { "user_id": member } } },
        ),
        Op::UpdateMany(
            ITEMS,
            doc! { "project_id": { "$in": ids }, "assignee_id": member },
            doc! { "$set": { "assignee_id": null }, "$inc": { "rev": 1_i64 } },
        ),
    ])
}

/// Saves the member list only if nobody else changed it since it was read. Without that,
/// two owners could demote each other at once and leave the organisation with none.
fn replace_members(org: &Org, old: &[OrgMember]) -> ApiResult<(Document, Document)> {
    if !org.members.iter().any(|m| m.role == OrgRole::Owner) {
        return Err(bad(
            "An organisation needs at least one owner. Make someone else owner first.",
        ));
    }
    Ok((
        doc! { "_id": org.id, "members": to_bson(old)? },
        doc! { "$set": { "members": to_bson(&org.members)? } },
    ))
}

#[derive(Deserialize)]
pub struct BuildMachines {
    enabled: bool,
}

/// Whether pipelines may run on the build machines of this server, or only on runners of the
/// organisation's own.
pub async fn use_build_machines(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
    Body(input): Body<BuildMachines>,
) -> ApiResult<Json<OrgView>> {
    let mut org = org_for(&state.db, &user, &slug, OrgRole::Admin).await?;
    let what = if input.enabled {
        "allowed"
    } else {
        "not allowed"
    };
    let ops = [
        Op::UpdateOne(
            ORGS,
            doc! { "_id": org.id },
            doc! { "$set": { "own_machines_only": !input.enabled } },
        ),
        audit::note(org.id, &user, "org.build_machines", what),
        live::org_changed(org.id),
    ];
    state.db.write_all(&ops).await?;
    org.own_machines_only = !input.enabled;
    state.work.notify_waiters();
    view(&state, &org, &user).await
}

/// Switches plan. A smaller plan is refused while the organisation is too big for it.
pub async fn change_plan(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
    Body(input): Body<PlanPatch>,
) -> ApiResult<Json<OrgView>> {
    let mut org = org_for(&state.db, &user, &slug, OrgRole::Owner).await?;
    if !state.plan_changes {
        return Err(ApiError::Forbidden(
            "Plans can't be changed here. Contact the operator.",
        ));
    }
    let limits = input.plan.limits();
    let mut filter = doc! { "_id": org.id, "plan": org.plan.as_str() };
    // The filter repeats both checks, so someone joining at this moment cannot get past them.
    if let Some(max) = limits.people {
        if org.members.len() as i64 > max {
            return Err(bad(format!(
                "That plan is for up to {max} people. Remove some first."
            )));
        }
        filter.insert(format!("members.{max}"), doc! { "$exists": false });
    }
    if let Some(max) = limits.projects {
        if org.project_count > max {
            return Err(bad(format!(
                "That plan is for up to {max} projects. Delete some first."
            )));
        }
        filter.insert("project_count", doc! { "$lte": max });
    }
    if let Some(max) = limits.storage {
        if org.storage_bytes > max {
            let max = megabytes(max);
            return Err(bad(format!(
                "That plan has room for {max} of files. Delete some first."
            )));
        }
        filter.insert("storage_bytes", doc! { "$lte": max });
    }
    let update = doc! { "$set": { "plan": input.plan.as_str() } };
    let ops = [
        Op::UpdateOne(ORGS, filter, update),
        audit::note(org.id, &user, "org.plan", input.plan.as_str()),
        live::org_changed(org.id),
    ];
    state.db.write_all(&ops).await?;
    org.plan = input.plan;
    view(&state, &org, &user).await
}

/// Someone's name, for the audit log.
pub async fn person_name(db: &Db, id: ObjectId) -> ApiResult<String> {
    let user = db.users().find_one(doc! { "_id": id }).await?;
    Ok(user.map_or_else(|| "Someone".into(), |user| user.name))
}

/// Adds a member in a transaction with `others`, as long as the plan has room.
pub async fn add_member(
    db: &Db,
    org: &Org,
    member: OrgMember,
    mut others: Vec<Op>,
) -> ApiResult<()> {
    let limit = org.plan.limits().people;
    check_room(limit, org.members.len() as i64)?;
    let mut filter = doc! {
        "_id": org.id,
        "plan": org.plan.as_str(),
        "members.user_id": { "$ne": member.user_id },
    };
    if let Some(max) = limit {
        // The last allowed place in the list must still be empty.
        filter.insert(format!("members.{}", max - 1), doc! { "$exists": false });
    }
    let push = doc! { "$push": { "members": to_document(&member)? } };
    others.push(Op::UpdateOne(ORGS, filter, push));
    others.push(live::org_changed(org.id));
    db.write_all(&others).await
}

pub fn check_room(limit: Option<i64>, people: i64) -> ApiResult<()> {
    if crate::plans::has_room(limit, people) {
        return Ok(());
    }
    let max = limit.unwrap_or_default();
    Err(ApiError::PlanLimit(format!(
        "This organisation's plan is for up to {max} people, counting invitations."
    )))
}
