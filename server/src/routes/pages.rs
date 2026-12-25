//! The wiki: pages in Markdown, in a tree, with every version kept.

use std::collections::HashSet;

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{Bson, DateTime, doc, oid::ObjectId, to_document};
use serde::{Deserialize, Deserializer, Serialize};

use super::{Body, Path, Query, discussion::mentioned, escape_regex, iso, object_id, text};
use crate::{
    AppState,
    auth::{CurrentUser, project_for},
    db::{Db, Op, PAGE_VERSIONS, PAGES, stale},
    error::{ApiError, ApiResult, bad},
    live,
    models::{PageVersion, Project, Reason, Role, User, WikiPage},
    notify::{About, tell},
};

const MISSING: ApiError = ApiError::NotFound("Page not found.");
const MAX_PAGES: usize = 2000;
const MAX_BODY: usize = 200_000;

/// A page in the tree, without its text.
#[derive(Serialize)]
pub struct Leaf {
    id: String,
    title: String,
    parent: Option<String>,
}

#[derive(Serialize)]
pub struct PageView {
    #[serde(flatten)]
    leaf: Leaf,
    body: String,
    rev: i64,
    updated_at: String,
    updated_by_name: String,
}

fn leaf(page: &WikiPage) -> Leaf {
    Leaf {
        id: page.id.to_hex(),
        title: page.title.clone(),
        parent: page.parent.map(|id| id.to_hex()),
    }
}

impl From<WikiPage> for PageView {
    fn from(p: WikiPage) -> Self {
        Self {
            leaf: leaf(&p),
            body: p.body,
            rev: p.rev,
            updated_at: iso(p.updated_at),
            updated_by_name: p.updated_by_name,
        }
    }
}

type ProjectAddress = Path<(String, String)>;
type PageAddress = Path<(String, String, String)>;

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
) -> ApiResult<Json<Vec<Leaf>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let pages = all(&state.db, &project).await?;
    Ok(Json(pages.iter().map(leaf).collect()))
}

/// All pages in order, without their text.
async fn all(db: &Db, project: &Project) -> ApiResult<Vec<WikiPage>> {
    let pages = db
        .pages()
        .aggregate([
            doc! { "$match": { "project_id": project.id } },
            doc! { "$sort": { "position": 1, "_id": 1 } },
            doc! { "$set": { "body": "" } },
        ])
        .with_type::<WikiPage>()
        .await?;
    Ok(pages.try_collect().await?)
}

async fn find(db: &Db, project: &Project, id: &str) -> ApiResult<WikiPage> {
    let filter = doc! { "_id": object_id(id, "Page")?, "project_id": project.id };
    db.pages().find_one(filter).await?.ok_or(MISSING)
}

pub async fn show(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): PageAddress,
) -> ApiResult<Json<PageView>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    Ok(Json(find(&state.db, &project, &id).await?.into()))
}

#[derive(Deserialize)]
pub struct NewPage {
    title: String,
    #[serde(default)]
    body: String,
    parent: Option<String>,
    #[serde(default)]
    mentions: Vec<String>,
}

fn version(page: &WikiPage, user: &User) -> ApiResult<Op> {
    let version = PageVersion {
        id: ObjectId::new(),
        project_id: page.project_id,
        page_id: page.id,
        rev: page.rev,
        title: page.title.clone(),
        body: page.body.clone(),
        by_name: user.name.clone(),
        at: page.updated_at,
    };
    Ok(Op::Insert(PAGE_VERSIONS, to_document(&version)?))
}

async fn tell_named(
    db: &Db,
    project: &Project,
    page: &WikiPage,
    user: &User,
    named: Vec<ObjectId>,
) -> ApiResult<Vec<Op>> {
    let about = About {
        number: 0,
        title: &page.title,
        label: Some("Page".into()),
        link: Some(format!("docs/{}", page.id)),
    };
    tell(
        db,
        project,
        &about,
        user,
        named.into_iter().map(|id| (id, Reason::Mentioned)),
        None,
    )
    .await
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
    Body(input): Body<NewPage>,
) -> ApiResult<(StatusCode, Json<PageView>)> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let pages = all(db, &project).await?;
    if pages.len() >= MAX_PAGES {
        return Err(bad(format!(
            "A project can have at most {MAX_PAGES} pages."
        )));
    }
    let parent = match &input.parent {
        Some(id) => Some(find(db, &project, id).await?.id),
        None => None,
    };
    let page = WikiPage {
        id: ObjectId::new(),
        project_id: project.id,
        title: text(&input.title, "Title", 1, 200)?,
        body: text(&input.body, "Text", 0, MAX_BODY)?,
        parent,
        position: pages.iter().map(|p| p.position).fold(0.0, f64::max) + 1.0,
        rev: 1,
        updated_at: DateTime::now(),
        updated_by_name: user.name.clone(),
    };
    let named = mentioned(db, &input.mentions, &page.body).await?;
    let mut ops = tell_named(db, &project, &page, &user, named).await?;
    ops.push(Op::Insert(PAGES, to_document(&page)?));
    ops.push(version(&page, &user)?);
    ops.push(live::pages_changed(project.id));
    db.write_all(&ops).await?;
    Ok((StatusCode::CREATED, Json(page.into())))
}

/// Tells "leave it where it is" from "move it to the top".
fn nullable<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(d).map(Some)
}

#[derive(Deserialize)]
pub struct PagePatch {
    /// The version the change was made to. Needed for changes to the text.
    rev: Option<i64>,
    title: Option<String>,
    body: Option<String>,
    #[serde(default)]
    mentions: Vec<String>,
    #[serde(default, deserialize_with = "nullable")]
    parent: Option<Option<String>>,
    /// Page to go in front of. Without one, a moved page goes last.
    before: Option<String>,
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): PageAddress,
    Body(input): Body<PagePatch>,
) -> ApiResult<Json<PageView>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let old = find(db, &project, &id).await?;
    let mut page = old.clone();
    let mut ops = Vec::new();

    if let Some(parent) = input.parent {
        let pages = all(db, &project).await?;
        page.parent = match parent {
            Some(parent) => Some(find(db, &project, &parent).await?.id),
            None => None,
        };
        // A page inside itself could never be reached again.
        let mut above = page.parent;
        let mut seen = HashSet::new();
        while let Some(id) = above.filter(|id| seen.insert(*id)) {
            if id == page.id {
                return Err(bad("A page can't be moved into itself."));
            }
            above = pages.iter().find(|p| p.id == id).and_then(|p| p.parent);
        }
        let before = input
            .before
            .as_deref()
            .map(|id| object_id(id, "Page"))
            .transpose()?;
        let others: Vec<&WikiPage> = pages.iter().filter(|p| p.id != page.id).collect();
        page.position = match before.and_then(|id| others.iter().position(|p| p.id == id)) {
            Some(0) => others[0].position - 1.0,
            Some(at) => f64::midpoint(others[at - 1].position, others[at].position),
            None => others.iter().map(|p| p.position).fold(0.0, f64::max) + 1.0,
        };
        // Moving a page is no change to its text, so it makes no version.
        let set = doc! { "parent": page.parent, "position": page.position };
        ops.push(Op::UpdateOne(
            PAGES,
            doc! { "_id": page.id },
            doc! { "$set": set },
        ));
    }

    if let Some(title) = input.title {
        page.title = text(&title, "Title", 1, 200)?;
    }
    if let Some(body) = input.body {
        page.body = text(&body, "Text", 0, MAX_BODY)?;
    }
    if page.title != old.title || page.body != old.body {
        if input.rev != Some(old.rev) {
            return Err(stale());
        }
        page.rev += 1;
        page.updated_at = DateTime::now();
        page.updated_by_name = user.name.clone();
        let set = doc! {
            "title": &page.title, "body": &page.body, "rev": page.rev,
            "updated_at": page.updated_at, "updated_by_name": &page.updated_by_name,
        };
        let same = doc! { "_id": page.id, "rev": old.rev };
        ops.push(Op::UpdateOne(PAGES, same, doc! { "$set": set }));
        ops.push(version(&page, &user)?);
        let before = mentioned(db, &input.mentions, &old.body).await?;
        let mut named = mentioned(db, &input.mentions, &page.body).await?;
        named.retain(|id| !before.contains(id));
        ops.extend(tell_named(db, &project, &page, &user, named).await?);
    }
    if !ops.is_empty() {
        ops.push(live::pages_changed(project.id));
        db.write_all(&ops).await?;
    }
    Ok(Json(page.into()))
}

/// Deletes a page with its versions. The pages below it move up to where it was.
pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): PageAddress,
) -> ApiResult<StatusCode> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let page = find(db, &project, &id).await?;
    let parent = page.parent.map_or(Bson::Null, Bson::from);
    db.write_all(&[
        Op::DeleteOne(PAGES, doc! { "_id": page.id }),
        Op::DeleteMany(PAGE_VERSIONS, doc! { "page_id": page.id }),
        Op::UpdateMany(
            PAGES,
            doc! { "project_id": project.id, "parent": page.id },
            doc! { "$set": { "parent": parent } },
        ),
        live::pages_changed(project.id),
    ])
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct VersionView {
    rev: i64,
    title: String,
    by_name: String,
    at: String,
    /// Only when a single version is asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<String>,
}

pub async fn versions(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): PageAddress,
) -> ApiResult<Json<Vec<VersionView>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let page = find(&state.db, &project, &id).await?;
    let filter = doc! { "page_id": page.id };
    let newest = doc! { "rev": -1 };
    let rows = state
        .db
        .page_versions()
        .find(filter)
        .sort(newest)
        .limit(200)
        .await?;
    let rows: Vec<PageVersion> = rows.try_collect().await?;
    let view = |v: PageVersion| VersionView {
        rev: v.rev,
        title: v.title,
        by_name: v.by_name,
        at: iso(v.at),
        body: None,
    };
    Ok(Json(rows.into_iter().map(view).collect()))
}

pub async fn one_version(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id, rev)): Path<(String, String, String, i64)>,
) -> ApiResult<Json<VersionView>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let page = find(&state.db, &project, &id).await?;
    let filter = doc! { "page_id": page.id, "rev": rev };
    let v = state
        .db
        .page_versions()
        .find_one(filter)
        .await?
        .ok_or(MISSING)?;
    Ok(Json(VersionView {
        rev: v.rev,
        title: v.title,
        by_name: v.by_name,
        at: iso(v.at),
        body: Some(v.body),
    }))
}

#[derive(Deserialize)]
pub struct Search {
    q: String,
}

#[derive(Serialize)]
pub struct Hit {
    id: String,
    title: String,
    /// The words around the first place it was found.
    part: String,
}

pub async fn search(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
    Query(search): Query<Search>,
) -> ApiResult<Json<Vec<Hit>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let q = text(&search.q, "Search", 1, 200)?;
    let like = doc! { "$regex": escape_regex(&q), "$options": "i" };
    let filter = doc! {
        "project_id": project.id, "$or": [{ "title": like.clone() }, { "body": like }],
    };
    let pages: Vec<WikiPage> = state
        .db
        .pages()
        .find(filter)
        .limit(50)
        .await?
        .try_collect()
        .await?;
    let q = q.to_lowercase();
    let part = |body: &str| {
        let line = body.lines().find(|line| line.to_lowercase().contains(&q));
        line.unwrap_or_default().trim().chars().take(200).collect()
    };
    let hit = |p: WikiPage| Hit {
        id: p.id.to_hex(),
        part: part(&p.body),
        title: p.title,
    };
    let mut hits: Vec<Hit> = pages.into_iter().map(hit).collect();
    // Pages that are about it before those that only mention it.
    hits.sort_by_key(|hit| !hit.title.to_lowercase().contains(&q));
    Ok(Json(hits))
}
