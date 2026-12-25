//! Decides who hears about a change, and writes their notifications.

use std::collections::HashMap;

use mongodb::bson::{DateTime, doc, oid::ObjectId, to_document};

use crate::{
    auth::can_open,
    db::{Db, NOTIFICATIONS, Op},
    error::ApiResult,
    live,
    models::{Notification, Project, Reason, User, WorkItem},
};

/// Notifications for these people, as writes to go with the change itself. Leaves out the
/// person who made the change and anyone who cannot open the project. Someone listed twice
/// hears once, for the first reason.
pub async fn notify(
    db: &Db,
    project: &Project,
    item: &WorkItem,
    actor: &User,
    people: impl IntoIterator<Item = (ObjectId, Reason)>,
    detail: Option<&str>,
) -> ApiResult<Vec<Op>> {
    let about = About {
        number: item.number,
        title: &item.title,
        label: None,
        link: None,
    };
    tell(db, project, &about, actor, people, detail).await
}

/// What a notification is about.
pub struct About<'a> {
    /// The work item, or 0 for anything else, which then has a label and a link.
    pub number: i64,
    pub title: &'a str,
    pub label: Option<String>,
    /// Where it is within the project's pages.
    pub link: Option<String>,
}

/// As `notify`, for anything in a project.
pub async fn tell(
    db: &Db,
    project: &Project,
    about: &About<'_>,
    actor: &User,
    people: impl IntoIterator<Item = (ObjectId, Reason)>,
    detail: Option<&str>,
) -> ApiResult<Vec<Op>> {
    let mut reasons = HashMap::new();
    for (person, reason) in people {
        if person != actor.id {
            reasons.entry(person).or_insert(reason);
        }
    }
    if reasons.is_empty() {
        return Ok(vec![]);
    }
    let Some(org) = db.orgs().find_one(doc! { "_id": project.org_id }).await? else {
        return Ok(vec![]);
    };
    let mut ops = Vec::new();
    for (user_id, reason) in reasons {
        if !can_open(&org, project, user_id) {
            continue;
        }
        let notification = Notification {
            id: ObjectId::new(),
            user_id,
            org_id: org.id,
            project_id: project.id,
            path: format!("{}/{}", org.slug, project.key),
            number: about.number,
            title: about.title.to_owned(),
            label: about.label.clone(),
            link: about.link.clone(),
            reason,
            detail: detail.map(|text| text.chars().take(200).collect()),
            actor_id: actor.id,
            actor_name: actor.name.clone(),
            read: false,
            created_at: DateTime::now(),
        };
        ops.push(Op::Insert(NOTIFICATIONS, to_document(&notification)?));
        ops.push(live::notified(user_id));
    }
    Ok(ops)
}
