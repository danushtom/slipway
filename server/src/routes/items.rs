use std::collections::{BTreeSet, HashMap};

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{Bson, DateTime, Document, doc, oid::ObjectId, to_document};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use super::{
    Body, Path, Query, cut_page,
    discussion::mentioned,
    escape_regex, iso, object_id,
    ranking::{self, Place},
    text,
};
use crate::{
    AppState,
    auth::{CurrentUser, project_for},
    db::{ACTIVITY, ATTACHMENTS, COMMENTS, Db, ITEMS, NOTIFICATIONS, ORGS, Op},
    error::{ApiError, ApiResult, bad},
    ledger, live,
    models::{Activity, Attachment, Category, Change, Kind, Project, Reason, Role, User, WorkItem},
    notify::notify,
    workflow::{field_value, show_value},
};

const MISSING: ApiError = ApiError::NotFound("Work item not found.");
const MAX_POINTS: f64 = 1000.0;

#[derive(Serialize)]
pub struct ItemView {
    number: i64,
    #[serde(rename = "type")]
    kind: Kind,
    title: String,
    state: String,
    priority: i32,
    points: Option<f64>,
    assignee_id: Option<String>,
    parent: Option<i64>,
    sprint_id: Option<String>,
    tags: Vec<String>,
    fields: Map<String, Value>,
    rank: f64,
    rev: i64,
    attachment_count: i64,
    created_at: String,
    updated_at: String,
    /// How many items sit under this one. Filled in for lists only.
    #[serde(skip_serializing_if = "Option::is_none")]
    child_count: Option<i64>,
}

impl From<&WorkItem> for ItemView {
    fn from(i: &WorkItem) -> Self {
        Self {
            number: i.number,
            kind: i.kind,
            title: i.title.clone(),
            state: i.state.clone(),
            priority: i.priority,
            points: i.points,
            assignee_id: i.assignee_id.map(|id| id.to_hex()),
            parent: i.parent,
            sprint_id: i.sprint_id.map(|id| id.to_hex()),
            tags: i.tags.clone(),
            fields: i
                .fields
                .iter()
                .map(|(id, value)| (id.clone(), value.clone().into_relaxed_extjson()))
                .collect(),
            rank: i.rank,
            rev: i.rev,
            attachment_count: i.attachment_count,
            created_at: iso(i.created_at),
            updated_at: iso(i.updated_at),
            child_count: None,
        }
    }
}

#[derive(Serialize)]
pub struct ItemDetail {
    #[serde(flatten)]
    item: ItemView,
    description: String,
    parent_item: Option<ItemRef>,
    /// Whether the person asking is told about comments and moves.
    following: bool,
}

#[derive(Serialize)]
struct ItemRef {
    number: i64,
    #[serde(rename = "type")]
    kind: Kind,
    title: String,
}

#[derive(Serialize)]
pub struct ItemPage {
    items: Vec<ItemView>,
    next: Option<String>,
    /// Number and combined points of all matching items. On the first page only.
    #[serde(flatten)]
    totals: Option<Totals>,
}

#[derive(Serialize)]
struct Totals {
    total: i64,
    points: f64,
}

#[derive(Deserialize)]
pub struct Filters {
    q: Option<String>,
    state: Option<String>,
    /// One type, or several separated by commas.
    #[serde(rename = "type")]
    kinds: Option<String>,
    /// A user id, or `none` for unassigned.
    assignee: Option<String>,
    /// A sprint id, or `none` for the backlog.
    sprint: Option<String>,
    /// An item number, or `none` for items at the top level.
    parent: Option<String>,
    tag: Option<String>,
    /// `next` from the previous page.
    after: Option<String>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
pub struct NewItem {
    #[serde(rename = "type")]
    kind: Kind,
    title: String,
    #[serde(default)]
    description: String,
    /// Ids of people the description names as "@Their Name".
    #[serde(default)]
    mentions: Vec<String>,
    /// The project's first state if left out.
    state: Option<String>,
    #[serde(default)]
    fields: HashMap<String, Value>,
    priority: Option<i32>,
    points: Option<f64>,
    assignee_id: Option<String>,
    parent: Option<i64>,
    sprint_id: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

impl TryFrom<ItemPatch> for NewItem {
    type Error = ApiError;

    /// For batches, where the same shape makes new items and changes others.
    fn try_from(p: ItemPatch) -> ApiResult<Self> {
        Ok(Self {
            kind: p.kind.ok_or_else(|| bad("Type is required."))?,
            title: p.title.ok_or_else(|| bad("Title is required."))?,
            description: p.description.unwrap_or_default(),
            mentions: p.mentions,
            state: p.state,
            fields: p.fields,
            priority: p.priority,
            points: p.points.flatten(),
            assignee_id: p.assignee_id.flatten(),
            parent: p.parent.flatten(),
            sprint_id: p.sprint_id.flatten(),
            tags: p.tags.unwrap_or_default(),
        })
    }
}

/// Fields left out stay as they are. For the nullable ones, `null` clears the value.
#[derive(Clone, Deserialize)]
pub struct ItemPatch {
    /// The version the change was made to.
    rev: Option<i64>,
    title: Option<String>,
    description: Option<String>,
    /// Ids of people the new description names as "@Their Name".
    #[serde(default)]
    mentions: Vec<String>,
    #[serde(rename = "type")]
    kind: Option<Kind>,
    state: Option<String>,
    /// Only the fields named here change. `null` clears one.
    #[serde(default)]
    fields: HashMap<String, Value>,
    priority: Option<i32>,
    #[serde(default, deserialize_with = "nullable")]
    points: Option<Option<f64>>,
    #[serde(default, deserialize_with = "nullable")]
    assignee_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    parent: Option<Option<i64>>,
    #[serde(default, deserialize_with = "nullable")]
    sprint_id: Option<Option<String>>,
    tags: Option<Vec<String>>,
}

impl ItemPatch {
    /// The parent it asks for, if any.
    pub fn parent_number(&self) -> Option<i64> {
        self.parent.flatten()
    }
}

/// Tells a field that is `null` (`Some(None)`) apart from one that is absent (`None`).
fn nullable<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Places an item beside another one, or last when neither neighbour is given.
#[derive(Deserialize)]
pub struct Reposition {
    state: String,
    before: Option<i64>,
    after: Option<i64>,
}

// ---- Handlers ----

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Query(filters): Query<Filters>,
) -> ApiResult<Json<ItemPage>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Viewer).await?;
    let mut filter = to_filter(&project, &filters)?;
    let limit = filters.limit.unwrap_or(50).clamp(1, 100);

    let all = match &filters.after {
        None => Some(filter.clone()),
        Some(after) => {
            let (rank, number) = parse_cursor(after).ok_or_else(|| bad("Page is not valid."))?;
            let past = doc! { "$or": [
                { "rank": { "$gt": rank } },
                { "rank": rank, "number": { "$gt": number } },
            ] };
            filter = doc! { "$and": [filter, past] };
            None
        }
    };
    let mut items: Vec<WorkItem> = db
        .items()
        .find(filter)
        .projection(doc! { "description": 0 })
        .sort(doc! { "rank": 1, "number": 1 })
        .limit(i64::from(limit) + 1)
        .await?
        .try_collect()
        .await?;
    let next = cut_page(&mut items, limit as usize, |i| {
        format!("{}_{}", i.rank, i.number)
    });

    Ok(Json(item_page(db, &project, items, next, all).await?))
}

/// Puts a page of items together. `all` is the filter to count by, for the first page.
pub async fn item_page(
    db: &Db,
    project: &Project,
    items: Vec<WorkItem>,
    next: Option<String>,
    all: Option<Document>,
) -> ApiResult<ItemPage> {
    let totals = match all {
        Some(filter) => Some(totals(db, filter).await?),
        None => None,
    };
    let children = child_counts(db, project.id, &items).await?;
    let views = items.iter().map(|item| {
        let child_count = Some(children.get(&item.number).copied().unwrap_or(0));
        ItemView {
            child_count,
            ..item.into()
        }
    });
    Ok(ItemPage {
        items: views.collect(),
        next,
        totals,
    })
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<NewItem>,
) -> ApiResult<(StatusCode, Json<ItemView>)> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let mut draft = draft(db, &project, &user, input).await?;
    check_tree(db, project.id, &[Spot::of(&draft.item)])
        .await
        .map_err(|(_, error)| error)?;
    draft.item.rank = ranking::last(db, project.id).await?;
    // Taken last, so input that fails validation does not leave a gap in the numbers.
    draft.item.number = db.next_numbers(project.id, 1).await?;
    let mut ops = insert(db, &project, &user, &draft).await?;
    ops.push(live::item_changed(project.id, draft.item.number));
    db.write_all(&ops).await?;
    Ok((StatusCode::CREATED, Json((&draft.item).into())))
}

/// An item that is about to be made, and the people its description names.
pub struct Draft {
    pub item: WorkItem,
    mentions: Vec<ObjectId>,
}

/// Checks everything about a new item but its place in the tree. It gets its number and rank
/// later.
pub async fn draft(db: &Db, project: &Project, user: &User, input: NewItem) -> ApiResult<Draft> {
    let now = DateTime::now();
    let start = match &input.state {
        Some(id) => project.state(id)?,
        None => &project.states[0],
    };
    let mut fields = Document::new();
    set_fields(project, input.kind, &input.fields, &mut fields)?;
    let mut item = WorkItem {
        id: ObjectId::new(),
        project_id: project.id,
        number: 0,
        kind: input.kind,
        title: text(&input.title, "Title", 1, 200)?,
        description: text(&input.description, "Description", 0, 20_000)?,
        state: start.id.clone(),
        category: start.category,
        fields,
        priority: priority(input.priority.unwrap_or(3))?,
        points: points(input.points)?,
        assignee_id: assignee(project, input.assignee_id.as_deref())?,
        parent: input.parent,
        sprint_id: sprint(db, project, input.sprint_id.as_deref())
            .await?
            .map(|(id, _)| id),
        tags: tags(input.tags)?,
        rank: 0.0,
        rev: 1,
        followers: vec![user.id],
        attachment_count: 0,
        source: None,
        created_at: now,
        updated_at: now,
    };
    let assigned = item.assignee_id;
    let mentions = mentioned(db, &input.mentions, &item.description).await?;
    // Everyone involved hears what happens next, each once.
    for id in assigned.iter().chain(&mentions) {
        if !item.followers.contains(id) {
            item.followers.push(*id);
        }
    }
    Ok(Draft { item, mentions })
}

/// What to write for a new item, once it has a number and a rank. Only those who follow it
/// are told about it.
pub async fn insert(
    db: &Db,
    project: &Project,
    user: &User,
    Draft { item, mentions }: &Draft,
) -> ApiResult<Vec<Op>> {
    let mut ops = vec![
        Op::Insert(ITEMS, to_document(item)?),
        Op::Insert(ACTIVITY, to_document(&activity(item, user, vec![]))?),
    ];
    ops.extend(ledger::record(None, Some(item)));
    let follows = |id: &ObjectId| item.followers.contains(id);
    let named: Vec<ObjectId> = mentions.iter().copied().filter(follows).collect();
    ops.extend(tell_named(db, project, item, user, &named).await?);
    let assigned = item.assignee_id.filter(follows);
    let people = assigned
        .filter(|id| !named.contains(id))
        .map(|id| (id, Reason::Assigned));
    ops.extend(notify(db, project, item, user, people, None).await?);
    Ok(ops)
}

pub async fn show(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
) -> ApiResult<Json<ItemDetail>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let item = find(&state.db, project.id, number).await?;
    detail(&state.db, item, &user).await
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
    Body(input): Body<ItemPatch>,
) -> ApiResult<Json<ItemDetail>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let old = find(db, project.id, number).await?;
    if input.rev.is_none() {
        return Err(bad("Send the revision that the change was made to."));
    }
    let edit = edit(db, &project, old, input).await?;
    check_tree(db, project.id, &[edit.spot()])
        .await
        .map_err(|(_, error)| error)?;
    if edit.changes.is_empty() {
        return detail(db, edit.new, &user).await;
    }
    let (new, mut ops) = save(db, &project, &user, edit, false).await?;
    ops.push(live::item_changed(project.id, number));
    db.write_all(&ops).await?;
    detail(db, new, &user).await
}

/// An item before and after a change that has been checked, but for its place in the tree.
pub struct Edit {
    pub old: WorkItem,
    pub new: WorkItem,
    pub changes: Vec<Change>,
    /// People the description names that it did not name before.
    named: Vec<ObjectId>,
}

impl Edit {
    pub fn spot(&self) -> Spot {
        Spot {
            retyped: self.new.kind != self.old.kind,
            ..Spot::of(&self.new)
        }
    }
}

pub async fn edit(db: &Db, project: &Project, old: WorkItem, input: ItemPatch) -> ApiResult<Edit> {
    if input.rev.is_some_and(|rev| rev != old.rev) {
        return Err(crate::db::stale());
    }
    let mut new = old.clone();
    let mut changes = Changes::default();
    if let Some(value) = input.title {
        new.title = text(&value, "Title", 1, 200)?;
        changes.add("title", Some(old.title.clone()), Some(new.title.clone()));
    }
    if let Some(value) = input.description {
        new.description = text(&value, "Description", 0, 20_000)?;
        if new.description != old.description {
            // Descriptions can be long, so the history records that one changed, not the text.
            changes.0.push(Change {
                field: "description".into(),
                from: None,
                to: None,
            });
        }
    }
    if let Some(value) = input.kind {
        new.kind = value;
        changes.add(
            "type",
            Some(old.kind.as_str().into()),
            Some(value.as_str().into()),
        );
    }
    if let Some(value) = input.state {
        change_state(project, &mut new, &value, &mut changes)?;
    }
    for change in set_fields(project, new.kind, &input.fields, &mut new.fields)? {
        changes.add(&change.field, change.from, change.to);
    }
    if let Some(value) = input.priority {
        new.priority = priority(value)?;
        changes.add(
            "priority",
            Some(old.priority.to_string()),
            Some(value.to_string()),
        );
    }
    if let Some(value) = input.points {
        new.points = points(value)?;
        changes.add(
            "points",
            old.points.map(|p| p.to_string()),
            value.map(|p| p.to_string()),
        );
    }
    if let Some(value) = input.assignee_id {
        new.assignee_id = assignee(project, value.as_deref())?;
        if new.assignee_id != old.assignee_id {
            let from = user_name(db, old.assignee_id).await?;
            let to = user_name(db, new.assignee_id).await?;
            changes.0.push(Change {
                field: "assignee".into(),
                from,
                to,
            });
        }
    }
    if let Some(value) = input.sprint_id {
        let target = sprint(db, project, value.as_deref()).await?;
        new.sprint_id = target.as_ref().map(|(id, _)| *id);
        if new.sprint_id != old.sprint_id {
            let from = match old.sprint_id {
                Some(id) => db
                    .sprints()
                    .find_one(doc! { "_id": id })
                    .await?
                    .map(|s| s.name),
                None => None,
            };
            let to = target.map(|(_, name)| name);
            changes.0.push(Change {
                field: "sprint".into(),
                from,
                to,
            });
        }
    }
    if let Some(value) = input.parent {
        new.parent = value;
        let label = |p: Option<i64>| p.map(|n| format!("{}-{n}", project.key));
        changes.add("parent", label(old.parent), label(new.parent));
    }
    if let Some(value) = input.tags {
        new.tags = tags(value)?;
        let label = |t: &[String]| (!t.is_empty()).then(|| t.join(", "));
        changes.add("tags", label(&old.tags), label(&new.tags));
    }

    // Someone who was named before has heard about it already.
    let old_names = mentioned(db, &input.mentions, &old.description).await?;
    let mut named = mentioned(db, &input.mentions, &new.description).await?;
    named.retain(|id| !old_names.contains(id));
    Ok(Edit {
        old,
        new,
        changes: changes.0,
        named,
    })
}

/// Moves an item to a column and position on the board, or to a position in the backlog.
pub async fn reposition(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
    Body(input): Body<Reposition>,
) -> ApiResult<Json<ItemView>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let place = match (input.before, input.after) {
        (Some(_), Some(_)) => return Err(bad("Give either before or after, not both.")),
        (Some(n), _) | (_, Some(n)) if n == number => {
            return Err(bad("An item cannot be placed beside itself."));
        }
        (Some(n), None) => Place::Before(n),
        (None, Some(n)) => Place::After(n),
        (None, None) => Place::Last,
    };
    // Checked first, so a wrong number does not cause any changes.
    find(db, project.id, number).await?;
    let rank = ranking::rank_for(db, project.id, number, place).await?;

    let mut item = find(db, project.id, number).await?;
    item.rank = rank;
    if item.state == input.state {
        // Order alone is not a content change: it keeps the revision, so dragging a card
        // does not make someone's open edit of it fail.
        db.write_all(&[
            Op::UpdateOne(
                ITEMS,
                doc! { "_id": item.id },
                doc! { "$set": { "rank": rank } },
            ),
            live::item_changed(project.id, number),
        ])
        .await?;
    } else {
        let edit = moved(&project, item, &input.state)?;
        let mut ops;
        (item, ops) = save(db, &project, &user, edit, false).await?;
        ops.push(live::item_changed(project.id, number));
        db.write_all(&ops).await?;
    }
    Ok(Json((&item).into()))
}

/// Deletes an item with its comments, files and history. Its children stay, without a parent.
pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
) -> ApiResult<StatusCode> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let item = find(db, project.id, number).await?;
    let files: Vec<Attachment> = db
        .attachments()
        .find(doc! { "item_id": item.id })
        .await?
        .try_collect()
        .await?;
    let size: i64 = files.iter().map(|file| file.size).sum();
    let mut ops = vec![
        // The count shows that no file was added since the list above was read.
        Op::DeleteOne(
            ITEMS,
            doc! { "_id": item.id, "attachment_count": files.len() as i64 },
        ),
        Op::DeleteMany(COMMENTS, doc! { "item_id": item.id }),
        Op::DeleteMany(ACTIVITY, doc! { "item_id": item.id }),
        Op::DeleteMany(ATTACHMENTS, doc! { "item_id": item.id }),
        Op::DeleteMany(
            NOTIFICATIONS,
            doc! { "project_id": project.id, "number": number },
        ),
        Op::UpdateMany(
            ITEMS,
            doc! { "project_id": project.id, "parent": number },
            doc! { "$set": { "parent": null }, "$inc": { "rev": 1_i64 } },
        ),
        live::item_changed(project.id, number),
    ];
    if size > 0 {
        let give_back = doc! { "$inc": { "storage_bytes": -size } };
        ops.push(Op::UpdateOne(
            ORGS,
            doc! { "_id": project.org_id },
            give_back,
        ));
    }
    ops.extend(ledger::record(Some(&item), None));
    db.write_all(&ops).await?;
    db.delete_files(&files.iter().map(|file| file.id).collect::<Vec<_>>())
        .await;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn follow(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
) -> ApiResult<StatusCode> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let update = doc! { "$addToSet": { "followers": user.id } };
    set_following(&state.db, project.id, number, update).await
}

pub async fn unfollow(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
) -> ApiResult<StatusCode> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let update = doc! { "$pull": { "followers": user.id } };
    set_following(&state.db, project.id, number, update).await
}

async fn set_following(
    db: &Db,
    project_id: ObjectId,
    number: i64,
    update: Document,
) -> ApiResult<StatusCode> {
    let filter = doc! { "project_id": project_id, "number": number };
    if db.items().update_one(filter, update).await?.matched_count == 0 {
        return Err(MISSING);
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---- Reading ----

pub async fn find(db: &Db, project_id: ObjectId, number: i64) -> ApiResult<WorkItem> {
    db.items()
        .find_one(doc! { "project_id": project_id, "number": number })
        .await?
        .ok_or(MISSING)
}

async fn detail(db: &Db, item: WorkItem, user: &User) -> ApiResult<Json<ItemDetail>> {
    let parent_item = match item.parent {
        Some(number) => {
            let filter = doc! { "project_id": item.project_id, "number": number };
            let parent = db.items().find_one(filter).await?;
            parent.map(|p| ItemRef {
                number: p.number,
                kind: p.kind,
                title: p.title,
            })
        }
        None => None,
    };
    Ok(Json(ItemDetail {
        item: (&item).into(),
        description: item.description,
        parent_item,
        following: item.followers.contains(&user.id),
    }))
}

pub fn to_filter(project: &Project, filters: &Filters) -> ApiResult<Document> {
    let mut filter = doc! { "project_id": project.id };
    if let Some(value) = &filters.state {
        filter.insert("state", &project.state(value)?.id);
    }
    if let Some(value) = &filters.kinds {
        filter.insert("type", doc! { "$in": value.split(',').collect::<Vec<_>>() });
    }
    if let Some(value) = &filters.assignee {
        filter.insert("assignee_id", id_or_none(value, "Assignee")?);
    }
    if let Some(value) = &filters.sprint {
        filter.insert("sprint_id", id_or_none(value, "Sprint")?);
    }
    if let Some(value) = &filters.parent {
        let parent = match value.as_str() {
            "none" => None,
            number => Some(
                number
                    .parse::<i64>()
                    .map_err(|_| bad("Parent is not a number."))?,
            ),
        };
        filter.insert("parent", parent);
    }
    if let Some(value) = &filters.tag {
        filter.insert("tags", value.to_lowercase());
    }
    if let Some(q) = filters
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
    {
        let q: String = q.chars().take(100).collect();
        let mut any = vec![doc! { "title": { "$regex": escape_regex(&q), "$options": "i" } }];
        // Both "#12" and "WEB-12" find item 12.
        let digits = q.rsplit(['#', '-']).next().unwrap_or_default();
        if let Ok(number) = digits.parse::<i64>() {
            any.push(doc! { "number": number });
        }
        filter.insert("$or", any);
    }
    Ok(filter)
}

fn parse_cursor(value: &str) -> Option<(f64, i64)> {
    let (rank, number) = value.split_once('_')?;
    let rank = rank.parse().ok().filter(|r: &f64| r.is_finite())?;
    Some((rank, number.parse().ok()?))
}

async fn totals(db: &Db, filter: Document) -> ApiResult<Totals> {
    let group = doc! { "_id": null, "total": { "$sum": 1_i64 }, "points": { "$sum": "$points" } };
    let mut found = db
        .items()
        .aggregate([doc! { "$match": filter }, doc! { "$group": group }])
        .await?;
    let row = found.try_next().await?.unwrap_or_default();
    Ok(Totals {
        total: row.get_i64("total").unwrap_or(0),
        // A sum over no numbers at all comes back as an integer zero.
        points: row.get("points").and_then(Bson::as_f64).unwrap_or(0.0),
    })
}

async fn child_counts(
    db: &Db,
    project_id: ObjectId,
    items: &[WorkItem],
) -> ApiResult<HashMap<i64, i64>> {
    let numbers: Vec<i64> = items.iter().map(|i| i.number).collect();
    let rows: Vec<Document> = db
        .items()
        .aggregate([
            doc! { "$match": { "project_id": project_id, "parent": { "$in": numbers } } },
            doc! { "$group": { "_id": "$parent", "count": { "$sum": 1_i64 } } },
        ])
        .await?
        .try_collect()
        .await?;
    Ok(rows
        .iter()
        .filter_map(|row| Some((row.get_i64("_id").ok()?, row.get_i64("count").ok()?)))
        .collect())
}

async fn user_name(db: &Db, id: Option<ObjectId>) -> ApiResult<Option<String>> {
    match id {
        Some(id) => Ok(db
            .users()
            .find_one(doc! { "_id": id })
            .await?
            .map(|u| u.name)),
        None => Ok(None),
    }
}

fn id_or_none(value: &str, label: &str) -> ApiResult<Option<ObjectId>> {
    if value == "none" {
        Ok(None)
    } else {
        object_id(value, label).map(Some)
    }
}

// ---- Writing ----

#[derive(Default)]
struct Changes(Vec<Change>);

impl Changes {
    fn add(&mut self, field: &str, from: Option<String>, to: Option<String>) {
        if from != to {
            self.0.push(Change {
                field: field.into(),
                from,
                to,
            });
        }
    }
}

pub fn activity(item: &WorkItem, user: &User, changes: Vec<Change>) -> Activity {
    Activity {
        id: ObjectId::new(),
        item_id: item.id,
        actor_id: user.id,
        actor_name: user.name.clone(),
        at: DateTime::now(),
        changes,
    }
}

/// Moves an item to the first finished state its workflow lets it go to.
pub async fn finish(db: &Db, project: &Project, user: &User, number: i64) -> ApiResult<()> {
    let old = find(db, project.id, number).await?;
    if old.category == Category::Done {
        return Ok(());
    }
    let done = project
        .states
        .iter()
        .filter(|state| state.category == Category::Done);
    let Some(state) = done
        .into_iter()
        .find(|s| project.moved_to(&old.state, &s.id).is_ok())
    else {
        return Err(bad(
            "The workflow does not let this item be finished from here.",
        ));
    };
    let edit = moved(project, old, &state.id)?;
    let (_, mut ops) = save(db, project, user, edit, false).await?;
    ops.push(live::item_changed(project.id, number));
    db.write_all(&ops).await
}

/// An item on its way to another state.
fn moved(project: &Project, old: WorkItem, to: &str) -> ApiResult<Edit> {
    let (mut new, mut changes) = (old.clone(), Changes::default());
    change_state(project, &mut new, to, &mut changes)?;
    Ok(Edit {
        old,
        new,
        changes: changes.0,
        named: vec![],
    })
}

/// What to write for an edited item: the item itself, its history entry and everything else
/// that follows from the change. It only works if nobody saves a newer revision before it.
/// When `quiet`, nobody is told and nobody starts to follow it.
pub async fn save(
    db: &Db,
    project: &Project,
    user: &User,
    edit: Edit,
    quiet: bool,
) -> ApiResult<(WorkItem, Vec<Op>)> {
    let Edit {
        old,
        new: mut item,
        changes,
        named,
    } = edit;
    let mut people = Vec::new();
    let assigned = item
        .assignee_id
        .filter(|id| !quiet && Some(*id) != old.assignee_id);
    people.extend(assigned.map(|id| (id, Reason::Assigned)));
    let moved = !quiet && item.state != old.state;
    if moved {
        people.extend(old.followers.iter().map(|id| (*id, Reason::Moved)));
    }
    let detail = moved.then(|| project.state(&item.state).map(|s| s.name.as_str()));
    let detail = detail.and_then(Result::ok);

    item.rev += 1;
    item.updated_at = DateTime::now();
    let mut set = to_document(&item)?;
    // These change without a new revision, so the copy read earlier may be out of date.
    for field in ["_id", "followers", "attachment_count"] {
        set.remove(field);
    }
    let mut update = doc! { "$set": set };
    let joining: Vec<ObjectId> = assigned.iter().chain(&named).copied().collect();
    if !joining.is_empty() {
        update.insert("$addToSet", doc! { "followers": { "$each": &joining } });
        item.followers.extend(joining);
    }
    let entry = activity(&item, user, changes);
    let mut ops = vec![
        Op::UpdateOne(ITEMS, doc! { "_id": item.id, "rev": old.rev }, update),
        Op::Insert(ACTIVITY, to_document(&entry)?),
    ];
    ops.extend(ledger::record(Some(&old), Some(&item)));
    ops.extend(tell_named(db, project, &item, user, &named).await?);
    people.retain(|(id, _)| !named.contains(id));
    ops.extend(notify(db, project, &item, user, people, detail).await?);
    Ok((item, ops))
}

/// Notifications for people the description names, with the part around the first name.
async fn tell_named(
    db: &Db,
    project: &Project,
    item: &WorkItem,
    user: &User,
    named: &[ObjectId],
) -> ApiResult<Vec<Op>> {
    let text = &item.description;
    let at = text.find('@').map_or(0, |at| {
        text[..at]
            .char_indices()
            .rev()
            .take(80)
            .last()
            .map_or(at, |(i, _)| i)
    });
    let people = named.iter().map(|id| (*id, Reason::Mentioned));
    notify(db, project, item, user, people, Some(&text[at..])).await
}

/// Moves an item to another state, if the workflow allows it.
fn change_state(
    project: &Project,
    item: &mut WorkItem,
    to: &str,
    changes: &mut Changes,
) -> ApiResult<()> {
    let target = project.moved_to(&item.state, to)?;
    if item.state != target.id {
        // The history keeps the names, since a state can be renamed or removed later.
        let from = project.state(&item.state).ok().map(|s| s.name.clone());
        changes.0.push(Change {
            field: "state".into(),
            from,
            to: Some(target.name.clone()),
        });
    }
    item.state = target.id.clone();
    item.category = target.category;
    Ok(())
}

/// Puts new values into an item's own fields. Returns what was set, changed or not.
fn set_fields(
    project: &Project,
    kind: Kind,
    values: &HashMap<String, Value>,
    fields: &mut Document,
) -> ApiResult<Vec<Change>> {
    for id in values.keys() {
        if !project.fields.iter().any(|f| f.id == *id) {
            return Err(bad("That field does not exist in this project."));
        }
    }
    let mut changed = Vec::new();
    // In the project's order, so that the history reads the same way every time.
    for field in &project.fields {
        let Some(value) = values.get(&field.id) else {
            continue;
        };
        let from = show_value(field, fields.get(&field.id));
        match field_value(field, kind, value)? {
            Some(value) => fields.insert(&field.id, value),
            None => fields.remove(&field.id),
        };
        let to = show_value(field, fields.get(&field.id));
        changed.push(Change {
            field: field.name.clone(),
            from,
            to,
        });
    }
    Ok(changed)
}

// ---- Validation ----

pub fn priority(value: i32) -> ApiResult<i32> {
    if (1..=4).contains(&value) {
        Ok(value)
    } else {
        Err(bad("Priority must be from 1 to 4."))
    }
}

pub fn points(value: Option<f64>) -> ApiResult<Option<f64>> {
    match value {
        Some(p) if !(0.0..=MAX_POINTS).contains(&p) => {
            Err(bad(format!("Points must be from 0 to {MAX_POINTS}.")))
        }
        other => Ok(other),
    }
}

/// Lowercases, removes duplicates and sorts, so "UI" and "ui" are the same tag.
pub fn tags(values: Vec<String>) -> ApiResult<Vec<String>> {
    let tags = values
        .iter()
        .map(|t| text(t, "Tag", 1, 30).map(|t| t.to_lowercase()))
        .collect::<ApiResult<BTreeSet<_>>>()?;
    if tags.len() > 20 {
        return Err(bad("An item can have at most 20 tags."));
    }
    Ok(tags.into_iter().collect())
}

pub fn assignee(project: &Project, id: Option<&str>) -> ApiResult<Option<ObjectId>> {
    let Some(id) = id else { return Ok(None) };
    let id = object_id(id, "Assignee")?;
    if !project.members.iter().any(|m| m.user_id == id) {
        return Err(bad("The assignee must be a member of the project."));
    }
    Ok(Some(id))
}

pub async fn sprint(
    db: &Db,
    project: &Project,
    id: Option<&str>,
) -> ApiResult<Option<(ObjectId, String)>> {
    let Some(id) = id else { return Ok(None) };
    let id = object_id(id, "Sprint")?;
    db.sprints()
        .find_one(doc! { "_id": id, "project_id": project.id })
        .await?
        .map(|s| Some((s.id, s.name)))
        .ok_or_else(|| bad("That sprint does not exist in this project."))
}

/// Where an item is to be in the tree.
#[derive(Clone, Copy)]
pub struct Spot {
    pub number: i64,
    pub kind: Kind,
    pub parent: Option<i64>,
    /// Whether it is of another type than before, which matters to the items under it.
    pub retyped: bool,
}

impl Spot {
    pub fn of(item: &WorkItem) -> Self {
        Self {
            number: item.number,
            kind: item.kind,
            parent: item.parent,
            retyped: false,
        }
    }
}

/// Checks that items fit under their parents and over their children, with all of them where
/// they are going to be. An error says which one does not fit.
pub async fn check_tree(
    db: &Db,
    project_id: ObjectId,
    spots: &[Spot],
) -> Result<(), (usize, ApiError)> {
    let mut kinds: HashMap<i64, Kind> = spots.iter().map(|s| (s.number, s.kind)).collect();
    let find = async |filter: Document| -> ApiResult<Vec<WorkItem>> {
        let few = doc! { "description": 0 };
        Ok(db
            .items()
            .find(filter)
            .projection(few)
            .await?
            .try_collect()
            .await?)
    };
    let others: Vec<i64> = spots.iter().filter_map(|s| s.parent).collect();
    if !others.is_empty() {
        let filter = doc! { "project_id": project_id, "number": { "$in": others } };
        for parent in find(filter).await.map_err(|e| (0, e))? {
            kinds.entry(parent.number).or_insert(parent.kind);
        }
    }
    for (at, spot) in spots.iter().enumerate() {
        let Some(parent) = spot.parent else { continue };
        let Some(parent) = kinds.get(&parent) else {
            let missing = "The parent item does not exist in this project.";
            return Err((at, bad(missing)));
        };
        if parent.level() >= spot.kind.level() {
            let reason = format!(
                "{} can't sit under {}.",
                spot.kind.called(),
                parent.called()
            );
            // A sentence begins with a capital.
            return Err((at, bad(reason.replacen('a', "A", 1))));
        }
    }
    let retyped: Vec<i64> = spots
        .iter()
        .filter(|s| s.retyped)
        .map(|s| s.number)
        .collect();
    if retyped.is_empty() {
        return Ok(());
    }
    // Those that move along were checked above.
    let moving: Vec<i64> = spots.iter().map(|s| s.number).collect();
    let filter = doc! {
        "project_id": project_id, "parent": { "$in": retyped }, "number": { "$nin": moving },
    };
    for child in find(filter).await.map_err(|e| (0, e))? {
        let over = |spot: &Spot| Some(spot.number) == child.parent;
        let Some(at) = spots.iter().position(over) else {
            continue;
        };
        if child.kind.level() <= spots[at].kind.level() {
            let (child, kind) = (child.kind.called(), spots[at].kind.called());
            return Err((
                at,
                bad(format!(
                    "This item has {child} under it, so it can't become {kind}."
                )),
            ));
        }
    }
    Ok(())
}
