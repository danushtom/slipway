//! Takes in work items from another tool. The interface reads the exported file and sends
//! them here in batches, parents before what is under them.

use std::collections::HashMap;

use axum::{Json, extract::State};
use chrono::Utc;
use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc, oid::ObjectId, to_document};
use serde::{Deserialize, Serialize};

use super::{
    Body, Path,
    items::{activity, assignee, check_parent, points, priority, sprint, tags},
    ranking, text,
};
use crate::{
    AppState, audit,
    auth::{CurrentUser, project_for},
    db::{ACTIVITY, COMMENTS, ITEMS, Op},
    error::{ApiResult, bad},
    ledger, live,
    models::{Comment, Kind, Role, WorkItem},
};

/// Items in one batch. Each is written with its history and comments in one transaction.
const MAX_BATCH: usize = 100;
const MAX_COMMENTS: usize = 500;

#[derive(Deserialize)]
pub struct Import {
    items: Vec<ImportItem>,
}

#[derive(Deserialize)]
pub struct ImportItem {
    /// What it was called in the other tool, such as "jira:SHOP-12".
    source: String,
    #[serde(rename = "type")]
    kind: Kind,
    title: String,
    #[serde(default)]
    description: String,
    state: String,
    priority: Option<i32>,
    points: Option<f64>,
    assignee_id: Option<String>,
    /// Number of an item that is in the project already.
    parent: Option<i64>,
    sprint_id: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    created_at: Option<chrono::DateTime<Utc>>,
    #[serde(default)]
    comments: Vec<ImportComment>,
}

#[derive(Deserialize)]
pub struct ImportComment {
    author: String,
    at: Option<chrono::DateTime<Utc>>,
    body: String,
}

#[derive(Serialize)]
pub struct Imported {
    source: String,
    number: i64,
    /// Whether an earlier import brought it already. It is left as it is now.
    existed: bool,
}

fn when(time: Option<chrono::DateTime<Utc>>, now: DateTime) -> DateTime {
    let time = time.map(|time| DateTime::from_millis(time.timestamp_millis()));
    // Nothing happened in the future, whatever a file says.
    time.filter(|time| *time < now).unwrap_or(now)
}

pub async fn import(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<Import>,
) -> ApiResult<Json<Vec<Imported>>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Admin).await?;
    if input.items.is_empty() || input.items.len() > MAX_BATCH {
        return Err(bad(format!("Send from 1 to {MAX_BATCH} items at a time.")));
    }
    let sources: Vec<&String> = input.items.iter().map(|item| &item.source).collect();
    let known = doc! { "project_id": project.id, "source": { "$in": sources } };
    let known: Vec<WorkItem> = db.items().find(known).await?.try_collect().await?;
    let mut known: HashMap<String, i64> = known
        .into_iter()
        .filter_map(|item| Some((item.source?, item.number)))
        .collect();

    let now = DateTime::now();
    let mut rank = ranking::last(db, project.id).await?;
    let mut done = Vec::new();
    let mut ops = Vec::new();
    for (index, new) in input.items.into_iter().enumerate() {
        let source = text(&new.source, "Source", 1, 200)?;
        if let Some(number) = known.get(&source) {
            done.push(Imported {
                source,
                number: *number,
                existed: true,
            });
            continue;
        }
        let explain = |error| match error {
            crate::error::ApiError::BadRequest(reason) => {
                bad(format!("{source} (item {}): {reason}", index + 1))
            }
            other => other,
        };
        if new.comments.len() > MAX_COMMENTS {
            return Err(explain(bad(format!(
                "It has more than {MAX_COMMENTS} comments."
            ))));
        }
        let start = project.state(&new.state).map_err(explain)?;
        if let Some(parent) = new.parent {
            check_parent(db, project.id, new.kind, parent)
                .await
                .map_err(explain)?;
        }
        let item = WorkItem {
            id: ObjectId::new(),
            project_id: project.id,
            number: db.next_number(project.id).await?,
            kind: new.kind,
            title: text(&new.title, "Title", 1, 200).map_err(explain)?,
            description: text(&new.description, "Description", 0, 20_000).map_err(explain)?,
            state: start.id.clone(),
            category: start.category,
            fields: Document::new(),
            priority: priority(new.priority.unwrap_or(3)).map_err(explain)?,
            points: points(new.points).map_err(explain)?,
            assignee_id: assignee(&project, new.assignee_id.as_deref()).map_err(explain)?,
            parent: new.parent,
            sprint_id: sprint(db, &project, new.sprint_id.as_deref())
                .await
                .map_err(explain)?
                .map(|(id, _)| id),
            tags: tags(new.tags).map_err(explain)?,
            rank,
            rev: 1,
            // Nobody asked to hear about these, so nobody does until they join in.
            followers: vec![],
            attachment_count: 0,
            source: Some(source.clone()),
            created_at: when(new.created_at, now),
            updated_at: now,
        };
        rank += ranking::STEP;
        ops.push(Op::Insert(ITEMS, to_document(&item)?));
        ops.push(Op::Insert(
            ACTIVITY,
            to_document(&activity(&item, &user, vec![]))?,
        ));
        ops.extend(ledger::record(None, Some(&item)));
        for comment in new.comments {
            let body: String = comment.body.trim().chars().take(10_000).collect();
            if body.is_empty() {
                continue;
            }
            let author: String = comment.author.trim().chars().take(80).collect();
            let comment = Comment {
                id: ObjectId::new(),
                item_id: item.id,
                // Only a name. A file must not be able to put words into someone's account.
                author_id: ObjectId::from_bytes([0; 12]),
                author_name: if author.is_empty() {
                    "Someone".into()
                } else {
                    author
                },
                body,
                mentions: vec![],
                created_at: when(comment.at, now),
            };
            ops.push(Op::Insert(COMMENTS, to_document(&comment)?));
        }
        known.insert(source.clone(), item.number);
        done.push(Imported {
            source,
            number: item.number,
            existed: false,
        });
    }
    let added = done.iter().filter(|item| !item.existed).count();
    if added > 0 {
        let word = if added == 1 { "item" } else { "items" };
        let target = format!("{added} {word} into {}", project.key);
        ops.push(audit::note(
            project.org_id,
            &user,
            "project.imported",
            target,
        ));
        ops.push(live::items_changed(project.id));
        db.write_all(&ops).await?;
    }
    Ok(Json(done))
}
