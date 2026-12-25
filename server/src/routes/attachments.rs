//! Files on work items. The contents are in GridFS, which splits them into small pieces, so
//! neither uploads nor downloads are ever held in memory whole.

use axum::{
    Json,
    body::Body as RawBody,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::Response,
};
use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, doc, to_document};
use serde::{Deserialize, Serialize};

use super::{
    Path, Query, iso,
    items::{activity, find},
    object_id,
    photos::image_type,
    text,
};
use crate::{
    AppState,
    auth::{CurrentUser, project_for},
    db::{ACTIVITY, ATTACHMENTS, ITEMS, Op},
    error::{ApiError, ApiResult, bad},
    live,
    models::{Attachment, Change, Role},
    store::{self, give_back},
};

const MAX_BYTES: i64 = 25 * 1024 * 1024;
const MAX_PER_ITEM: i64 = 100;
const MISSING: ApiError = ApiError::NotFound("File not found.");

#[derive(Serialize)]
pub struct AttachmentView {
    id: String,
    name: String,
    size: i64,
    /// Whether browsers can safely show it in the page.
    is_image: bool,
    /// The comment it belongs to, if it came with one.
    comment_id: Option<String>,
    uploaded_by: String,
    created_at: String,
}

impl From<Attachment> for AttachmentView {
    fn from(a: Attachment) -> Self {
        Self {
            id: a.id.to_hex(),
            is_image: a.content_type.starts_with("image/"),
            comment_id: a.comment_id.map(|id| id.to_hex()),
            name: a.name,
            size: a.size,
            uploaded_by: a.uploaded_by_name,
            created_at: iso(a.created_at),
        }
    }
}

#[derive(Deserialize)]
pub struct UploadParams {
    name: String,
}

/// Keeps only the last part of a path, without characters that confuse file systems.
fn file_name(value: &str) -> ApiResult<String> {
    let last = value.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .filter(|c| !c.is_control() && !"<>:\"|?*".contains(*c))
        .collect();
    text(clean.trim_matches('.'), "File name", 1, 200)
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
) -> ApiResult<Json<Vec<AttachmentView>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let item = find(&state.db, project.id, number).await?;
    let files: Vec<Attachment> = state
        .db
        .attachments()
        .find(doc! { "item_id": item.id })
        .sort(doc! { "_id": 1 })
        .await?
        .try_collect()
        .await?;
    Ok(Json(files.into_iter().map(Into::into).collect()))
}

/// The request body is the file itself.
pub async fn upload(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
    Query(params): Query<UploadParams>,
    headers: HeaderMap,
    body: RawBody,
) -> ApiResult<(StatusCode, Json<AttachmentView>)> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let item = find(db, project.id, number).await?;
    let name = file_name(&params.name)?;
    if item.attachment_count >= MAX_PER_ITEM {
        return Err(bad(format!(
            "An item can have at most {MAX_PER_ITEM} files."
        )));
    }
    let stored = store::receive(db, project.org_id, &name, MAX_BYTES, &headers, body).await?;

    let attachment = Attachment {
        id: stored.id,
        org_id: project.org_id,
        project_id: project.id,
        item_id: item.id,
        comment_id: None,
        name: name.clone(),
        content_type: image_type(&stored.start)
            .unwrap_or("application/octet-stream")
            .into(),
        size: stored.size,
        uploaded_by: user.id,
        uploaded_by_name: user.name.clone(),
        created_at: DateTime::now(),
    };
    let change = Change {
        field: "attachment".into(),
        from: None,
        to: Some(name),
    };
    let saved = db
        .write_all(&[
            // Room is checked again as it is taken, so uploads at the same time cannot share it.
            stored.room(),
            Op::UpdateOne(
                ITEMS,
                doc! { "_id": item.id },
                doc! { "$inc": { "attachment_count": 1_i64 } },
            ),
            Op::Insert(ATTACHMENTS, to_document(&attachment)?),
            Op::Insert(
                ACTIVITY,
                to_document(&activity(&item, &user, vec![change]))?,
            ),
            live::item_changed(project.id, item.number),
        ])
        .await;
    if let Err(error) = saved {
        db.delete_files(&[stored.id]).await;
        return Err(error);
    }
    Ok((StatusCode::CREATED, Json(attachment.into())))
}

pub async fn download(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
) -> ApiResult<Response> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let filter = doc! { "_id": object_id(&id, "File")?, "project_id": project.id };
    let file = state
        .db
        .attachments()
        .find_one(filter)
        .await?
        .ok_or(MISSING)?;
    store::send(
        &state.db,
        file.id,
        &file.name,
        &file.content_type,
        file.size,
    )
    .await
}

pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let filter = doc! { "_id": object_id(&id, "File")?, "project_id": project.id };
    let file = db
        .attachments()
        .find_one(filter.clone())
        .await?
        .ok_or(MISSING)?;
    let item = db
        .items()
        .find_one(doc! { "_id": file.item_id })
        .await?
        .ok_or(MISSING)?;
    let change = Change {
        field: "attachment".into(),
        from: Some(file.name),
        to: None,
    };
    db.write_all(&[
        Op::DeleteOne(ATTACHMENTS, filter),
        Op::UpdateOne(
            ITEMS,
            doc! { "_id": item.id },
            doc! { "$inc": { "attachment_count": -1_i64 } },
        ),
        give_back(file.org_id, file.size),
        Op::Insert(
            ACTIVITY,
            to_document(&activity(&item, &user, vec![change]))?,
        ),
        live::item_changed(project.id, item.number),
    ])
    .await?;
    db.delete_files(&[file.id]).await;
    Ok(StatusCode::NO_CONTENT)
}
