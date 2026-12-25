//! Comments and change history of a work item, newest first.

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::{
    Collection,
    bson::{DateTime, doc, oid::ObjectId, to_document},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{
    Body, Page, Path, Query, attachments::AttachmentView, cut_page, iso, items::find, object_id,
    text,
};
use crate::{
    AppState,
    auth::{CurrentUser, project_for},
    db::{ATTACHMENTS, COMMENTS, Db, ITEMS, Op},
    error::{ApiResult, bad},
    live,
    models::{Activity, Attachment, Change, Comment, Reason, Role, User},
    notify::notify,
};

#[derive(Serialize)]
pub struct CommentView {
    id: String,
    author_id: String,
    author_name: String,
    body: String,
    /// Ids of the people named in it.
    mentions: Vec<String>,
    /// Files that were sent with it.
    attachments: Vec<AttachmentView>,
    created_at: String,
}

impl From<Comment> for CommentView {
    fn from(c: Comment) -> Self {
        Self {
            id: c.id.to_hex(),
            author_id: c.author_id.to_hex(),
            author_name: c.author_name,
            body: c.body,
            mentions: c.mentions.iter().map(|id| id.to_hex()).collect(),
            attachments: vec![],
            created_at: iso(c.created_at),
        }
    }
}

#[derive(Serialize)]
pub struct ActivityView {
    id: String,
    actor_name: String,
    at: String,
    changes: Vec<Change>,
}

impl From<Activity> for ActivityView {
    fn from(a: Activity) -> Self {
        Self {
            id: a.id.to_hex(),
            actor_name: a.actor_name,
            at: iso(a.at),
            changes: a.changes,
        }
    }
}

#[derive(Deserialize)]
pub struct PageParams {
    after: Option<String>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
pub struct NewComment {
    body: String,
    /// Ids of people the text names as "@Their Name".
    #[serde(default)]
    mentions: Vec<String>,
    /// Ids of files the same person just added to the item, to go with the comment.
    #[serde(default)]
    attachments: Vec<String>,
}

async fn newest<T, V>(
    collection: Collection<T>,
    item: ObjectId,
    params: PageParams,
    id: fn(&T) -> ObjectId,
) -> ApiResult<Json<Page<V>>>
where
    T: DeserializeOwned + Send + Sync + Unpin,
    V: From<T>,
{
    let limit = params.limit.unwrap_or(20).clamp(1, 100);
    let mut filter = doc! { "item_id": item };
    if let Some(after) = params.after {
        filter.insert("_id", doc! { "$lt": object_id(&after, "Page")? });
    }
    let mut rows: Vec<T> = collection
        .find(filter)
        .sort(doc! { "_id": -1 })
        .limit(i64::from(limit) + 1)
        .await?
        .try_collect()
        .await?;
    let next = cut_page(&mut rows, limit as usize, |row| id(row).to_hex());
    Ok(Json(Page {
        items: rows.into_iter().map(V::from).collect(),
        next,
    }))
}

pub async fn comments(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
    Query(params): Query<PageParams>,
) -> ApiResult<Json<Page<CommentView>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let item = find(&state.db, project.id, number).await?;
    let mut page: Json<Page<CommentView>> =
        newest(state.db.comments(), item.id, params, |c| c.id).await?;
    let ids: Vec<ObjectId> = page
        .items
        .iter()
        .filter_map(|c| c.id.parse().ok())
        .collect();
    let files: Vec<Attachment> = state
        .db
        .attachments()
        .find(doc! { "item_id": item.id, "comment_id": { "$in": ids } })
        .sort(doc! { "_id": 1 })
        .await?
        .try_collect()
        .await?;
    for file in files {
        let comment = file.comment_id.map(|id| id.to_hex());
        if let Some(comment) = page
            .items
            .iter_mut()
            .find(|c| Some(&c.id) == comment.as_ref())
        {
            comment.attachments.push(file.into());
        }
    }
    Ok(page)
}

pub async fn activity(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
    Query(params): Query<PageParams>,
) -> ApiResult<Json<Page<ActivityView>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let item = find(&state.db, project.id, number).await?;
    newest(state.db.activity(), item.id, params, |a| a.id).await
}

pub async fn add_comment(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
    Body(input): Body<NewComment>,
) -> ApiResult<(StatusCode, Json<CommentView>)> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let item = find(db, project.id, number).await?;
    // Files can speak for themselves; without any, a comment needs words.
    let least = usize::from(input.attachments.is_empty());
    let body = text(&input.body, "Comment", least, 10_000)?;
    let files = own_files(db, &user, item.id, &input.attachments).await?;
    let comment = Comment {
        id: ObjectId::new(),
        item_id: item.id,
        author_id: user.id,
        author_name: user.name.clone(),
        mentions: mentioned(db, &input.mentions, &body).await?,
        body,
        created_at: DateTime::now(),
    };
    let people = (comment.mentions.iter().map(|id| (*id, Reason::Mentioned)))
        .chain(item.followers.iter().map(|id| (*id, Reason::Commented)));
    let names = files
        .iter()
        .map(|file| file.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let about = if comment.body.is_empty() {
        &names
    } else {
        &comment.body
    };
    let mut ops = notify(db, &project, &item, &user, people, Some(about)).await?;
    for file in &files {
        // Taken only if it is still free, so a file never ends up in two comments.
        let free = doc! { "_id": file.id, "comment_id": null };
        let set = doc! { "$set": { "comment_id": comment.id } };
        ops.push(Op::UpdateOne(ATTACHMENTS, free, set));
    }
    ops.push(Op::Insert(COMMENTS, to_document(&comment)?));
    ops.push(live::comments_changed(project.id, number));
    // Whoever joins the discussion follows it from now on.
    let mut joining = comment.mentions.clone();
    joining.push(user.id);
    joining.retain(|id| !item.followers.contains(id));
    if !joining.is_empty() {
        let update = doc! { "$addToSet": { "followers": { "$each": joining } } };
        ops.push(Op::UpdateOne(ITEMS, doc! { "_id": item.id }, update));
    }
    db.write_all(&ops).await?;
    let id = comment.id;
    let mut view = CommentView::from(comment);
    view.attachments = files
        .into_iter()
        .map(|file| {
            Attachment {
                comment_id: Some(id),
                ..file
            }
            .into()
        })
        .collect();
    Ok((StatusCode::CREATED, Json(view)))
}

/// Files with these ids, provided this person added them to this item and they are not part
/// of a comment yet.
async fn own_files(
    db: &Db,
    user: &User,
    item: ObjectId,
    ids: &[String],
) -> ApiResult<Vec<Attachment>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    if ids.len() > 20 {
        return Err(bad("A comment can have at most 20 files."));
    }
    let ids = ids
        .iter()
        .map(|id| object_id(id, "File"))
        .collect::<ApiResult<Vec<_>>>()?;
    let count = ids.len();
    let filter = doc! {
        "_id": { "$in": ids }, "item_id": item, "uploaded_by": user.id, "comment_id": null,
    };
    let files: Vec<Attachment> = db
        .attachments()
        .find(filter)
        .sort(doc! { "_id": 1 })
        .await?
        .try_collect()
        .await?;
    if files.len() != count {
        return Err(bad("One of the files can't be added to this comment."));
    }
    Ok(files)
}

/// The people out of `ids` whose name really is in the text.
pub async fn mentioned(db: &Db, ids: &[String], body: &str) -> ApiResult<Vec<ObjectId>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    if ids.len() > 20 {
        return Err(bad("A comment can mention at most 20 people."));
    }
    let ids = ids
        .iter()
        .map(|id| object_id(id, "Person"))
        .collect::<ApiResult<Vec<_>>>()?;
    let users: Vec<User> = db
        .users()
        .find(doc! { "_id": { "$in": ids } })
        .await?
        .try_collect()
        .await?;
    let named = users
        .into_iter()
        .filter(|u| body.contains(&format!("@{}", u.name)));
    Ok(named.map(|u| u.id).collect())
}
