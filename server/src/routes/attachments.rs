//! Files on work items. The contents are in GridFS, which splits them into small pieces, so
//! neither uploads nor downloads are ever held in memory whole.

use axum::{
    Json,
    body::Body as RawBody,
    extract::State,
    http::{
        HeaderMap, HeaderName, StatusCode,
        header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE},
    },
    response::IntoResponse,
};
use futures_util::{AsyncWriteExt, StreamExt, TryStreamExt};
use mongodb::bson::{Bson, DateTime, doc, oid::ObjectId, to_document};
use serde::{Deserialize, Serialize};
use tokio_util::{compat::FuturesAsyncReadCompatExt, io::ReaderStream};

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
    db::{ACTIVITY, ATTACHMENTS, ITEMS, ORGS, Op},
    error::{ApiError, ApiResult, bad},
    live,
    models::{Attachment, Change, Role},
    plans::megabytes,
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
    uploaded_by: String,
    created_at: String,
}

impl From<Attachment> for AttachmentView {
    fn from(a: Attachment) -> Self {
        Self {
            id: a.id.to_hex(),
            is_image: a.content_type.starts_with("image/"),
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
    let too_big = || bad(format!("A file can be up to {}.", megabytes(MAX_BYTES)));
    let declared: i64 = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(0);
    if declared > MAX_BYTES {
        return Err(too_big());
    }
    let org = db
        .orgs()
        .find_one(doc! { "_id": project.org_id })
        .await?
        .ok_or(ApiError::NotFound("Organisation not found."))?;
    let limit = org.plan.limits().storage;
    let check_room = |size: i64| match limit {
        Some(max) if org.storage_bytes + size > max => Err(ApiError::PlanLimit(format!(
            "This organisation's plan has room for {} of files.",
            megabytes(max)
        ))),
        _ => Ok(()),
    };
    check_room(declared)?;

    let id = ObjectId::new();
    let mut file = db
        .files()
        .open_upload_stream(&name)
        .id(Bson::ObjectId(id))
        .await?;
    let mut size = 0_i64;
    let mut start = Vec::new();
    let mut chunks = body.into_data_stream();
    let received: ApiResult<()> = async {
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(|_| bad("The upload was interrupted."))?;
            size += chunk.len() as i64;
            // The size a sender declares is not to be trusted, so count what arrives.
            if size > MAX_BYTES {
                return Err(too_big());
            }
            if start.len() < 16 {
                start.extend(chunk.iter().take(16));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| ApiError::Internal(e.to_string()))?;
        }
        if size == 0 {
            return Err(bad("That file is empty."));
        }
        check_room(size)
    }
    .await;
    if let Err(error) = received {
        let _ = file.abort().await;
        return Err(error);
    }
    file.close()
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    let attachment = Attachment {
        id,
        org_id: org.id,
        project_id: project.id,
        item_id: item.id,
        name: name.clone(),
        content_type: image_type(&start)
            .unwrap_or("application/octet-stream")
            .into(),
        size,
        uploaded_by: user.id,
        uploaded_by_name: user.name.clone(),
        created_at: DateTime::now(),
    };
    // Room is checked again as it is taken, so uploads at the same time cannot share it.
    let mut room = doc! { "_id": org.id };
    if let Some(max) = limit {
        room.insert("storage_bytes", doc! { "$lte": max - size });
    }
    let change = Change {
        field: "attachment".into(),
        from: None,
        to: Some(name),
    };
    let saved = db
        .write_all(&[
            Op::UpdateOne(ORGS, room, doc! { "$inc": { "storage_bytes": size } }),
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
        db.delete_files(&[id]).await;
        return Err(error);
    }
    Ok((StatusCode::CREATED, Json(attachment.into())))
}

pub async fn download(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): Path<(String, String, String)>,
) -> ApiResult<impl IntoResponse> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let filter = doc! { "_id": object_id(&id, "File")?, "project_id": project.id };
    let file = state
        .db
        .attachments()
        .find_one(filter)
        .await?
        .ok_or(MISSING)?;
    let contents = state
        .db
        .files()
        .open_download_stream(Bson::ObjectId(file.id))
        .await?;
    // Only pictures open in the browser. Anything else, such as a web page with scripts in
    // it, is always saved instead.
    let kind = if file.content_type.starts_with("image/") {
        "inline"
    } else {
        "attachment"
    };
    let headers: [(HeaderName, String); 4] = [
        (CONTENT_TYPE, file.content_type),
        (CONTENT_LENGTH, file.size.to_string()),
        (
            CONTENT_DISPOSITION,
            format!("{kind}; filename*=UTF-8''{}", percent_encode(&file.name)),
        ),
        (CACHE_CONTROL, "private, max-age=31536000, immutable".into()),
    ];
    let stream = ReaderStream::with_capacity(contents.compat(), 64 * 1024);
    Ok((headers, RawBody::from_stream(stream)))
}

fn percent_encode(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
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
        Op::UpdateOne(
            ORGS,
            doc! { "_id": file.org_id },
            doc! { "$inc": { "storage_bytes": -file.size } },
        ),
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
