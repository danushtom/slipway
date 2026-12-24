//! Comments and change history of a work item, newest first.

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::{
    Collection,
    bson::{DateTime, doc, oid::ObjectId, to_document},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{Body, Page, Path, Query, cut_page, iso, items::find, object_id, text};
use crate::{
    AppState,
    auth::{CurrentUser, project_for},
    db::{COMMENTS, Db, ITEMS, Op},
    error::{ApiResult, bad},
    live,
    models::{Activity, Change, Comment, Reason, Role, User},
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
    newest(state.db.comments(), item.id, params, |c| c.id).await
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
    let body = text(&input.body, "Comment", 1, 10_000)?;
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
    let mut ops = notify(db, &project, &item, &user, people, Some(&comment.body)).await?;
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
    Ok((StatusCode::CREATED, Json(comment.into())))
}

/// The people out of `ids` whose name really is in the text.
async fn mentioned(db: &Db, ids: &[String], body: &str) -> ApiResult<Vec<ObjectId>> {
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
