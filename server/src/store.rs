//! Puts files into the database's file store and takes them out again, piece by piece, so
//! that a large file is never held in memory whole.

use axum::{
    body::Body as RawBody,
    http::{
        HeaderMap, HeaderName,
        header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE},
    },
    response::{IntoResponse, Response},
};
use futures_util::{AsyncWriteExt, StreamExt};
use mongodb::bson::{Bson, doc, oid::ObjectId};
use sha2::{Digest, Sha256};
use tokio_util::{compat::FuturesAsyncReadCompatExt, io::ReaderStream};

use crate::{
    db::{Db, ORGS, Op},
    error::{ApiError, ApiResult, bad},
    plans::megabytes,
};

/// A file that has arrived but has no record yet. Whoever took it in writes one together with
/// `room`, or deletes the file again.
pub struct Stored {
    pub id: ObjectId,
    pub size: i64,
    pub sha256: String,
    /// The first bytes, which tell what kind of file it is.
    pub start: Vec<u8>,
    org_id: ObjectId,
    limit: Option<i64>,
}

impl Stored {
    /// Takes the space the file needs. Fails when others took it in the meantime.
    pub fn room(&self) -> Op {
        let mut room = doc! { "_id": self.org_id };
        if let Some(max) = self.limit {
            room.insert("storage_bytes", doc! { "$lte": max - self.size });
        }
        Op::UpdateOne(ORGS, room, doc! { "$inc": { "storage_bytes": self.size } })
    }
}

/// Gives back the space of files that are deleted.
pub fn give_back(org_id: ObjectId, size: i64) -> Op {
    // Not `UpdateOne`: the organisation itself may be on its way out.
    Op::UpdateMany(
        ORGS,
        doc! { "_id": org_id },
        doc! { "$inc": { "storage_bytes": -size } },
    )
}

pub async fn receive(
    db: &Db,
    org_id: ObjectId,
    name: &str,
    max_bytes: i64,
    headers: &HeaderMap,
    body: RawBody,
) -> ApiResult<Stored> {
    let too_big = || bad(format!("A file can be up to {}.", megabytes(max_bytes)));
    let declared: i64 = headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(0);
    if declared > max_bytes {
        return Err(too_big());
    }
    let org = db.orgs().find_one(doc! { "_id": org_id }).await?;
    let org = org.ok_or(ApiError::NotFound("Organisation not found."))?;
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
        .open_upload_stream(name)
        .id(Bson::ObjectId(id))
        .await?;
    let mut size = 0_i64;
    let mut start = Vec::new();
    let mut hasher = Sha256::new();
    let mut chunks = body.into_data_stream();
    let received: ApiResult<()> = async {
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk.map_err(|_| bad("The upload was interrupted."))?;
            size += chunk.len() as i64;
            // The size a sender declares is not to be trusted, so count what arrives.
            if size > max_bytes {
                return Err(too_big());
            }
            if start.len() < 16 {
                start.extend(chunk.iter().take(16));
            }
            hasher.update(&chunk);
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
    Ok(Stored {
        id,
        size,
        sha256: hex::encode(hasher.finalize()),
        start,
        org_id,
        limit,
    })
}

/// Sends a stored file. Only pictures should open in the browser; anything else, such as a
/// web page with scripts in it, must always be saved instead.
pub async fn send(
    db: &Db,
    id: ObjectId,
    name: &str,
    content_type: &str,
    size: i64,
) -> ApiResult<Response> {
    let contents = db.files().open_download_stream(Bson::ObjectId(id)).await?;
    let way = if content_type.starts_with("image/") {
        "inline"
    } else {
        "attachment"
    };
    let headers: [(HeaderName, String); 4] = [
        (CONTENT_TYPE, content_type.to_owned()),
        (CONTENT_LENGTH, size.to_string()),
        (
            CONTENT_DISPOSITION,
            format!("{way}; filename*=UTF-8''{}", percent_encode(name)),
        ),
        (CACHE_CONTROL, "private, max-age=31536000, immutable".into()),
    ];
    let stream = ReaderStream::with_capacity(contents.compat(), 64 * 1024);
    Ok((headers, RawBody::from_stream(stream)).into_response())
}

pub fn percent_encode(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}
