//! Makes and changes many work items in one go, for files that are brought in and for
//! programs. All of it is saved, or none. A preview says what would happen instead.

use std::collections::HashMap;

use axum::{Json, extract::State};
use chrono::Utc;
use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, doc, oid::ObjectId, to_document};
use serde::{Deserialize, Serialize};

use super::{
    Body, Path,
    items::{Draft, Edit, ItemPatch, Spot, check_tree, draft, edit, insert, save},
    ranking, text,
};
use crate::{
    AppState, audit,
    auth::{CurrentUser, project_access},
    db::{COMMENTS, Db, Op},
    error::{ApiError, ApiResult, bad},
    live,
    models::{Change, Comment, Project, Role, User, WorkItem},
};

/// Items in one batch. Each is written with its history and comments in one transaction.
const MAX_BATCH: usize = 100;
const MAX_COMMENTS: usize = 500;

#[derive(Deserialize)]
pub struct Batch {
    items: Vec<Entry>,
    /// Changes nothing, and says what would happen.
    #[serde(default)]
    preview: bool,
    /// Tells nobody. For work that was brought in from elsewhere and is no news.
    #[serde(default)]
    quiet: bool,
    /// Whether items that came in before are changed, or left as they are now.
    #[serde(default)]
    update_known: bool,
}

#[derive(Deserialize)]
struct Entry {
    /// The item to change. A new one is made if this is left out.
    number: Option<i64>,
    /// What it was called where it comes from, such as "jira:SHOP-12". The same one is never
    /// made twice.
    source: Option<String>,
    /// What to call it when something is wrong with it, such as "Row 12".
    label: Option<String>,
    /// Puts it under another item of this batch, by its place in there, starting at 0.
    parent_at: Option<usize>,
    created_at: Option<chrono::DateTime<Utc>>,
    #[serde(default)]
    comments: Vec<OldComment>,
    #[serde(flatten)]
    values: ItemPatch,
}

#[derive(Clone, Deserialize)]
struct OldComment {
    author: String,
    at: Option<chrono::DateTime<Utc>>,
    body: String,
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Created,
    Changed,
    /// Nothing about it is different.
    Same,
    /// It came in before and is left as it is now.
    Known,
    Wrong,
}

#[derive(Serialize)]
pub struct Done {
    /// Not known yet for a new item in a preview.
    pub number: Option<i64>,
    outcome: Outcome,
    changes: Vec<Change>,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

impl Done {
    pub fn new(number: Option<i64>, outcome: Outcome) -> Self {
        Self {
            number,
            outcome,
            changes: vec![],
            problem: None,
        }
    }

    pub fn wrong(reason: String) -> Self {
        Self {
            problem: Some(reason),
            ..Self::new(None, Outcome::Wrong)
        }
    }
}

/// What is going to happen to an entry.
enum Step {
    New(Box<Draft>, Vec<OldComment>),
    Change(Box<Edit>),
    Known(i64),
    /// The same source as an entry before it.
    Again(usize),
    Wrong(String),
}

fn when(time: Option<chrono::DateTime<Utc>>, now: DateTime) -> DateTime {
    let time = time.map(|time| DateTime::from_millis(time.timestamp_millis()));
    // Nothing happened in the future, whatever a file says.
    time.filter(|time| *time < now).unwrap_or(now)
}

/// Stands in for the number of a new item until it gets one.
fn stand_in(at: usize) -> i64 {
    -(at as i64) - 1
}

pub async fn apply(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<Batch>,
) -> ApiResult<Json<Vec<Done>>> {
    let db = &state.db;
    let access = project_access(db, &user, &org, &key, Role::Member).await?;
    let is_admin = access.role_of(&user) == Some(Role::Admin);
    let project = access.project;
    if input.items.is_empty() || input.items.len() > MAX_BATCH {
        return Err(bad(format!("Send from 1 to {MAX_BATCH} items at a time.")));
    }
    let (labels, mut steps) = plan(db, &project, &user, &input, is_admin).await?;
    place(db, &project, &mut steps, &input.items).await?;

    if !input.preview {
        let wrong = |step: &Step| match step {
            Step::Wrong(reason) => Some(reason.clone()),
            _ => None,
        };
        let mut problems = labels
            .iter()
            .zip(&steps)
            .filter_map(|(label, step)| Some(format!("{label}: {}", wrong(step)?)));
        let first: Vec<String> = problems.by_ref().take(5).collect();
        if !first.is_empty() {
            let more = match problems.count() {
                0 => String::new(),
                more => format!(" And {more} more like this."),
            };
            return Err(bad(format!("{}{more}", first.join(" "))));
        }
        let done = write(db, &project, &user, input, steps).await?;
        return Ok(Json(done));
    }
    let done = steps.into_iter().map(|step| match step {
        Step::New(..) => Done::new(None, Outcome::Created),
        Step::Change(edit) if edit.changes.is_empty() => {
            Done::new(Some(edit.old.number), Outcome::Same)
        }
        Step::Change(edit) => Done {
            changes: edit.changes,
            ..Done::new(Some(edit.old.number), Outcome::Changed)
        },
        Step::Known(number) => Done::new(Some(number), Outcome::Known),
        Step::Again(_) => Done::new(None, Outcome::Known),
        Step::Wrong(reason) => Done::wrong(reason),
    });
    Ok(Json(done.collect()))
}

/// Works out what each entry comes down to, and what to call it. Mistakes in an entry become
/// a step of their own, so that all of them can be shown at once.
async fn plan(
    db: &Db,
    project: &Project,
    user: &User,
    input: &Batch,
    is_admin: bool,
) -> ApiResult<(Vec<String>, Vec<Step>)> {
    let sources: Vec<&String> = input
        .items
        .iter()
        .filter_map(|i| i.source.as_ref())
        .collect();
    let numbers: Vec<i64> = input.items.iter().filter_map(|i| i.number).collect();
    let mut by_source = HashMap::new();
    let mut by_number = HashMap::new();
    let filter = doc! { "project_id": project.id, "$or": [
        { "source": { "$in": sources } }, { "number": { "$in": numbers } },
    ] };
    let found: Vec<WorkItem> = db.items().find(filter).await?.try_collect().await?;
    for item in found {
        if let Some(source) = &item.source {
            by_source.insert(source.clone(), item.number);
        }
        by_number.insert(item.number, item);
    }
    let mut seen_sources: HashMap<&str, usize> = HashMap::new();
    let mut labels = Vec::new();
    let mut steps = Vec::new();
    for (at, entry) in input.items.iter().enumerate() {
        let label = match (&entry.label, &entry.source, entry.number) {
            (Some(label), ..) => label.chars().take(60).collect(),
            (_, Some(source), _) => source.chars().take(60).collect(),
            (.., Some(number)) => format!("{}-{number}", project.key),
            _ => format!("Item {}", at + 1),
        };
        labels.push(label);
        let known = entry
            .source
            .as_ref()
            .and_then(|s| by_source.get(s))
            .copied();
        let step = async {
            if let Some(source) = &entry.source {
                text(source, "Source", 1, 200)?;
                if let Some(first) = seen_sources.insert(source, at) {
                    seen_sources.insert(source, first);
                    return Ok(Step::Again(first));
                }
            }
            if entry
                .values
                .parent_number()
                .is_some_and(|parent| parent < 1)
            {
                return Err(bad("The parent item does not exist in this project."));
            }
            let old = !entry.comments.is_empty() || entry.created_at.is_some();
            if old && !is_admin {
                return Err(bad("Only admins can bring in comments and earlier dates."));
            }
            if entry.comments.len() > MAX_COMMENTS {
                return Err(bad(format!("It has more than {MAX_COMMENTS} comments.")));
            }
            let Some(number) = entry.number.or(known) else {
                let made = draft(db, project, user, entry.values.clone().try_into()?).await?;
                return Ok(Step::New(Box::new(made), entry.comments.clone()));
            };
            if entry.number.is_none() && !input.update_known {
                return Ok(Step::Known(number));
            }
            let missing = || bad("There is no item with that number in this project.");
            // Taken out, so that a second change to the same item is noticed.
            let item = by_number.remove(&number).ok_or_else(missing)?;
            let change = edit(db, project, item, entry.values.clone()).await?;
            Ok(Step::Change(Box::new(change)))
        };
        steps.push(step.await.or_else(explain)?);
    }
    Ok((labels, steps))
}

/// Turns what is wrong with one entry into a step. Anything else is not the entry's fault.
fn explain(error: ApiError) -> ApiResult<Step> {
    match error {
        ApiError::BadRequest(reason) | ApiError::Conflict(reason) => Ok(Step::Wrong(reason)),
        ApiError::NotFound(reason) => Ok(Step::Wrong(reason.into())),
        other => Err(other),
    }
}

/// Puts items under others of the same batch, and checks that all of them fit where they go.
async fn place(db: &Db, project: &Project, steps: &mut [Step], entries: &[Entry]) -> ApiResult<()> {
    let number_of = |step: &Step, at: usize| match step {
        Step::New(..) => Some(stand_in(at)),
        Step::Change(edit) => Some(edit.old.number),
        Step::Known(number) => Some(*number),
        Step::Again(_) | Step::Wrong(_) => None,
    };
    let numbers: Vec<Option<i64>> = steps
        .iter()
        .enumerate()
        .map(|(at, s)| number_of(s, at))
        .collect();
    for (at, step) in steps.iter_mut().enumerate() {
        if let Step::New(draft, _) = step {
            draft.item.number = stand_in(at);
        }
        let Some(parent_at) = entries[at].parent_at else {
            continue;
        };
        let parent = numbers.get(parent_at).copied().flatten();
        let (Some(parent), true) = (parent, parent_at != at) else {
            *step =
                Step::Wrong("The item it goes under is wrong too, or not in this batch.".into());
            continue;
        };
        match step {
            Step::New(draft, _) => draft.item.parent = Some(parent),
            Step::Change(edit) if edit.new.parent != Some(parent) => {
                let label = |n: i64| (n > 0).then(|| format!("{}-{n}", project.key));
                edit.changes.retain(|change| change.field != "parent");
                edit.changes.push(Change {
                    field: "parent".into(),
                    from: edit.old.parent.and_then(label),
                    to: Some(label(parent).unwrap_or_else(|| "a new item".into())),
                });
                edit.new.parent = Some(parent);
            }
            _ => {}
        }
    }
    // One entry that does not fit is marked and left out of the next look at the others.
    loop {
        let (places, spots): (Vec<usize>, Vec<Spot>) = steps
            .iter()
            .enumerate()
            .filter_map(|(at, step)| match step {
                Step::New(draft, _) => Some((at, Spot::of(&draft.item))),
                Step::Change(edit) => Some((at, edit.spot())),
                _ => None,
            })
            .unzip();
        match check_tree(db, project.id, &spots).await {
            Ok(()) => return Ok(()),
            Err((at, error)) => {
                steps[*places.get(at).unwrap_or(&0)] = explain(error)?;
            }
        }
    }
}

async fn write(
    db: &Db,
    project: &Project,
    user: &User,
    input: Batch,
    mut steps: Vec<Step>,
) -> ApiResult<Vec<Done>> {
    let now = DateTime::now();
    let mut rank = ranking::last(db, project.id).await?;
    let made = steps.iter().filter(|s| matches!(s, Step::New(..))).count();
    let mut number = match made {
        0 => 0,
        made => db.next_numbers(project.id, made).await?,
    };
    // Numbers go out in the order of the batch, and take the place of what stood in for them.
    let mut real: HashMap<i64, i64> = HashMap::new();
    for (at, step) in steps.iter_mut().enumerate() {
        if let Step::New(draft, _) = step {
            draft.item.number = number;
            draft.item.rank = rank;
            draft.item.source = input.items[at].source.clone();
            draft.item.created_at = when(input.items[at].created_at, now);
            if input.quiet {
                // Nobody asked to hear about these, so nobody does until they join in.
                draft.item.followers.clear();
            }
            real.insert(stand_in(at), number);
            number += 1;
            rank += ranking::STEP;
        }
    }
    let settle = |parent: Option<i64>| parent.map(|n| real.get(&n).copied().unwrap_or(n));

    let (mut done, mut ops, mut changed): (Vec<Done>, _, _) = (Vec::new(), Vec::new(), 0);
    for step in steps {
        match step {
            Step::New(mut draft, comments) => {
                draft.item.parent = settle(draft.item.parent);
                ops.extend(insert(db, project, user, &draft).await?);
                for comment in comments {
                    ops.extend(old_comment(draft.item.id, comment, now)?);
                }
                done.push(Done::new(Some(draft.item.number), Outcome::Created));
            }
            Step::Change(edit) if edit.changes.is_empty() => {
                done.push(Done::new(Some(edit.old.number), Outcome::Same));
            }
            Step::Change(mut edit) => {
                edit.new.parent = settle(edit.new.parent);
                for change in &mut edit.changes {
                    if change.field == "parent" {
                        change.to = edit.new.parent.map(|n| format!("{}-{n}", project.key));
                    }
                }
                done.push(Done {
                    changes: edit.changes.clone(),
                    ..Done::new(Some(edit.old.number), Outcome::Changed)
                });
                ops.extend(save(db, project, user, *edit, input.quiet).await?.1);
                changed += 1;
            }
            Step::Known(number) => done.push(Done::new(Some(number), Outcome::Known)),
            Step::Again(first) => done.push(Done::new(done[first].number, Outcome::Known)),
            Step::Wrong(reason) => return Err(bad(reason)),
        }
    }
    if ops.is_empty() {
        return Ok(done);
    }
    if input.quiet {
        let target = match (made, changed) {
            (made, 0) => format!("{made} new in {}", project.key),
            (0, changed) => format!("{changed} changed in {}", project.key),
            (made, changed) => format!("{made} new and {changed} changed in {}", project.key),
        };
        ops.push(audit::note(
            project.org_id,
            user,
            "project.imported",
            target,
        ));
    }
    ops.push(live::items_changed(project.id));
    db.write_all(&ops).await?;
    Ok(done)
}

fn old_comment(item_id: ObjectId, comment: OldComment, now: DateTime) -> ApiResult<Option<Op>> {
    let body: String = comment.body.trim().chars().take(10_000).collect();
    if body.is_empty() {
        return Ok(None);
    }
    let author: String = comment.author.trim().chars().take(80).collect();
    let comment = Comment {
        id: ObjectId::new(),
        item_id,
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
    Ok(Some(Op::Insert(COMMENTS, to_document(&comment)?)))
}
