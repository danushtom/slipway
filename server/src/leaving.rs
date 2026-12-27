//! Deleting an account, and with it what is known about the person.

use std::time::Duration;

use futures_util::TryStreamExt;
use mongodb::bson::{Document, doc, oid::ObjectId};

use crate::{
    AppState, ai, audit,
    db::{
        ACTIVITY, ATTACHMENTS, AUDIT, BUILD_TIME, COMMENTS, CONNECTION_TOKENS, CONNECTIONS, Db,
        INVITATIONS, ITEMS, JOBS, KEPT, MAIL_TOKENS, NOTIFICATIONS, ORGS, Op, PACKAGES,
        PAGE_VERSIONS, PAGES, PARTINGS, PHOTOS, PROJECTS, PULL_COMMENTS, PULLS, PURGES, QUERIES,
        RUNNERS, RUNS, SECRETS, SESSIONS, TEST_RUNS, TOKENS, USERS,
    },
    error::{ApiResult, bad},
    live, mail,
    models::{Org, OrgRole, Project, User},
    routes::orgs::parting_ops,
};

/// What is shown in place of the name of someone who is gone.
pub const GONE: &str = "Deleted account";

/// What becomes of someone's organisations when they delete their account.
pub struct Consequences {
    /// Nobody else is in these, so they go too.
    pub alone: Vec<Org>,
    /// Others are in these, but nobody else is an owner. Someone has to take over first.
    pub stuck: Vec<Org>,
    /// These go on without them.
    pub others: Vec<Org>,
}

pub async fn consequences(db: &Db, user_id: ObjectId) -> ApiResult<Consequences> {
    let theirs = doc! { "members.user_id": user_id };
    let orgs = db.orgs().find(theirs).sort(doc! { "name": 1 }).await?;
    let mut all = Consequences {
        alone: vec![],
        stuck: vec![],
        others: vec![],
    };
    for org in orgs.try_collect::<Vec<Org>>().await? {
        let is_owner = |m: &&crate::models::OrgMember| m.role == OrgRole::Owner;
        let mut owners = org.members.iter().filter(is_owner);
        if org.members.len() == 1 {
            all.alone.push(org);
        } else if owners.any(|m| m.user_id != user_id) {
            all.others.push(org);
        } else {
            all.stuck.push(org);
        }
    }
    Ok(all)
}

/// Takes an organisation away with everything in it. Its projects are emptied afterwards by
/// `Rest`.
pub async fn removal_ops(db: &Db, org: &Org) -> ApiResult<(Vec<Op>, Vec<ObjectId>)> {
    let inside = doc! { "org_id": org.id };
    let projects = db.projects().find(inside.clone()).await?;
    let projects: Vec<Project> = projects.try_collect().await?;
    let members = mongodb::bson::to_bson(&org.members)?;
    // Not if someone joined, or a project was added, in the meantime.
    let same = doc! { "_id": org.id, "members": members, "project_count": org.project_count };
    let mut ops = vec![Op::DeleteOne(ORGS, same)];
    for project in &projects {
        ops.push(Op::DeleteOne(PROJECTS, doc! { "_id": project.id }));
        ops.push(Op::Insert(PURGES, doc! { "_id": project.id }));
        ops.push(live::project_changed(org.id, project.id));
    }
    for name in [RUNNERS, AUDIT, INVITATIONS, ai::CHATS, ai::USE] {
        ops.push(Op::DeleteMany(name, inside.clone()));
    }
    ops.push(Op::DeleteMany(BUILD_TIME, doc! { "payer": org.id }));
    ops.push(live::org_changed(org.id));
    Ok((ops, projects.iter().map(|p| p.id).collect()))
}

/// What is left to do once something is deleted, and takes longer. If the server stops before
/// it is done, `Db::clean_up` goes on at the next start.
#[must_use]
#[derive(Default)]
pub struct Rest {
    projects: Vec<ObjectId>,
    parting: Option<Document>,
}

impl Rest {
    pub async fn finish(self, state: &AppState) {
        for wait in [1, 5, 30, 0] {
            match self.once(state).await {
                Ok(()) => return,
                Err(error) => tracing::warn!(?error, "deleting did not finish yet"),
            }
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
        tracing::error!("deleting will go on at the next start");
    }

    /// Can be done again from the beginning after a failure.
    async fn once(&self, state: &AppState) -> ApiResult<()> {
        for project in &self.projects {
            state.db.purge_project(&state.git, *project).await?;
        }
        match &self.parting {
            Some(parting) => forget(&state.db, parting).await,
            None => Ok(()),
        }
    }
}

/// Removes an organisation, for whoever runs the server.
pub async fn remove_org(state: &AppState, org: &Org) -> ApiResult<Rest> {
    let (ops, projects) = removal_ops(&state.db, org).await?;
    state.db.write_all(&ops).await?;
    Ok(Rest {
        projects,
        parting: None,
    })
}

/// Deletes an account. Nobody can use it from here on. What the person wrote for others
/// stays, but no longer under their name.
pub async fn delete_account(state: &AppState, user: &User) -> ApiResult<Rest> {
    let db = &state.db;
    let all = consequences(db, user.id).await?;
    if !all.stuck.is_empty() {
        let names: Vec<&str> = all.stuck.iter().map(|org| org.name.as_str()).collect();
        return Err(bad(format!(
            "Others still need {}. Make someone else owner there first, or remove everyone.",
            names.join(" and ")
        )));
    }
    let (mut ops, mut projects) = (Vec::new(), Vec::new());
    for org in &all.alone {
        let (theirs, inside) = removal_ops(db, org).await?;
        ops.extend(theirs);
        projects.extend(inside);
    }
    // Some records only hold a name. They are found by it where nobody else has the same.
    let mut named_in = Vec::new();
    for org in &all.others {
        ops.extend(parting_ops(db, org, user.id).await?);
        ops.push(audit::note(org.id, user, "member.deleted", &user.name));
        let others: Vec<ObjectId> = org.members.iter().map(|m| m.user_id).collect();
        let same = doc! { "_id": { "$in": others, "$ne": user.id }, "name": &user.name };
        if db.users().find_one(same).await?.is_none() {
            named_in.push(org.id);
        }
    }
    let theirs = doc! { "user_id": user.id };
    let connections = db.connections().find(theirs.clone()).await?;
    let connections: Vec<_> = connections.map_ok(|c| c.id).try_collect().await?;
    let tokens = doc! { "connection_id": { "$in": connections } };
    ops.push(Op::DeleteMany(CONNECTION_TOKENS, tokens));
    for name in [
        SESSIONS,
        TOKENS,
        CONNECTIONS,
        "app_codes",
        ai::CHATS,
        MAIL_TOKENS,
        NOTIFICATIONS,
    ] {
        ops.push(Op::DeleteMany(name, theirs.clone()));
    }
    let private = doc! { "owner_id": user.id, "shared": false };
    ops.push(Op::DeleteMany(QUERIES, private));
    ops.push(Op::DeleteMany(INVITATIONS, doc! { "email": &user.email }));
    ops.push(Op::DeleteMany(PHOTOS, doc! { "_id": user.id }));
    ops.push(Op::DeleteMany(BUILD_TIME, doc! { "payer": user.id }));
    ops.push(Op::DeleteOne(USERS, doc! { "_id": user.id }));
    let parting = doc! { "_id": user.id, "name": &user.name, "orgs": named_in };
    ops.push(Op::Insert(PARTINGS, parting.clone()));
    db.write_all(&ops).await?;
    mail::send_farewell(state, user);
    Ok(Rest {
        projects,
        parting: Some(parting),
    })
}

/// Takes the name of someone who left out of what others keep.
pub async fn forget(db: &Db, parting: &Document) -> ApiResult<()> {
    let (Ok(id), Ok(name)) = (parting.get_object_id("_id"), parting.get_str("name")) else {
        return Ok(());
    };
    for (collection, by, shown) in [
        (COMMENTS, "author_id", "author_name"),
        (ACTIVITY, "actor_id", "actor_name"),
        (ATTACHMENTS, "uploaded_by", "uploaded_by_name"),
        (PULLS, "author_id", "author_name"),
        (PULL_COMMENTS, "author_id", "author_name"),
        (RUNS, "started_by", "started_by_name"),
        (QUERIES, "owner_id", "owner_name"),
        (NOTIFICATIONS, "actor_id", "actor_name"),
    ] {
        db.change_many(
            collection,
            doc! { by: id },
            doc! { "$set": { shown: GONE } },
        )
        .await?;
    }
    let orgs = parting.get_array("orgs").cloned().unwrap_or_default();
    let inside = doc! { "org_id": { "$in": orgs } };
    db.change_many(
        INVITATIONS,
        doc! { "org_id": inside.get("org_id"), "invited_by": name },
        doc! { "$set": { "invited_by": GONE } },
    )
    .await?;
    let projects = db.projects().find(inside).await?;
    let projects: Vec<ObjectId> = projects.map_ok(|p| p.id).try_collect().await?;
    for (collection, shown) in [
        (PAGES, "updated_by_name"),
        (PAGE_VERSIONS, "by_name"),
        (TEST_RUNS, "created_by_name"),
        (PACKAGES, "added_by"),
        (KEPT, "added_by"),
        (SECRETS, "updated_by"),
        (JOBS, "approved_by"),
        (PULLS, "closed_by"),
    ] {
        let filter = doc! { "project_id": { "$in": &projects }, shown: name };
        db.change_many(collection, filter, doc! { "$set": { shown: GONE } })
            .await?;
    }
    for project in projects {
        db.rename_inside(project, name, GONE).await?;
    }
    let followed = doc! { "$pull": { "followers": id } };
    db.change_many(ITEMS, doc! { "followers": id }, followed)
        .await?;
    db.parting_done(id).await
}
