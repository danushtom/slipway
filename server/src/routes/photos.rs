//! Profile photos. The browser crops and shrinks a picture before sending it, so these are
//! small enough to keep in MongoDB beside everything else.

use axum::{
    Json,
    body::Bytes,
    extract::{State, rejection::BytesRejection},
    http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderName, X_CONTENT_TYPE_OPTIONS},
    response::IntoResponse,
};
use mongodb::bson::{Binary, doc, oid::ObjectId, spec::BinarySubtype, to_document};

use super::{Path, accounts::UserView, object_id};
use crate::{
    AppState,
    auth::CurrentUser,
    db::{Op, PHOTOS, USERS},
    error::{ApiError, ApiResult, bad},
    models::{Photo, User},
};

pub const MAX_BYTES: usize = 1024 * 1024;

const MISSING: ApiError = ApiError::NotFound("No photo.");

/// Goes by the file's own signature, not the type the sender claims. Formats that can carry
/// scripts, such as SVG, are never accepted.
pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n', ..] => Some("image/png"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

pub async fn upload(
    State(state): State<AppState>,
    CurrentUser(mut user): CurrentUser,
    body: Result<Bytes, BytesRejection>,
) -> ApiResult<Json<UserView>> {
    let bytes = body.map_err(|_| bad("The photo must be smaller than 1 MB."))?;
    let content_type =
        image_type(&bytes).ok_or_else(|| bad("The photo must be a JPEG, PNG or WebP picture."))?;
    let photo = Photo {
        user_id: user.id,
        content_type: content_type.into(),
        data: Binary {
            subtype: BinarySubtype::Generic,
            bytes: bytes.into(),
        },
    };
    // A new version gives the photo a new address, so browsers can cache the old one forever.
    let version = ObjectId::new().to_hex();
    state
        .db
        .write_all(&[
            Op::DeleteMany(PHOTOS, doc! { "_id": user.id }),
            Op::Insert(PHOTOS, to_document(&photo)?),
            Op::UpdateOne(
                USERS,
                doc! { "_id": user.id },
                doc! { "$set": { "photo": &version } },
            ),
        ])
        .await?;
    user.photo = Some(version);
    Ok(Json(user.into()))
}

pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(mut user): CurrentUser,
) -> ApiResult<Json<UserView>> {
    state
        .db
        .write_all(&[
            Op::DeleteMany(PHOTOS, doc! { "_id": user.id }),
            Op::UpdateOne(
                USERS,
                doc! { "_id": user.id },
                doc! { "$set": { "photo": null } },
            ),
        ])
        .await?;
    user.photo = None;
    Ok(Json(user.into()))
}

/// Serves a photo to its owner and to people in an organisation with them.
pub async fn show(
    State(state): State<AppState>,
    CurrentUser(viewer): CurrentUser,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let id = object_id(&id, "User")?;
    if !may_see(&state, &viewer, id).await? {
        return Err(MISSING);
    }
    let photo = state
        .db
        .photos()
        .find_one(doc! { "_id": id })
        .await?
        .ok_or(MISSING)?;
    let headers: [(HeaderName, String); 3] = [
        (CONTENT_TYPE, photo.content_type),
        (CACHE_CONTROL, "private, max-age=31536000, immutable".into()),
        (X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
    ];
    Ok((headers, photo.data.bytes))
}

async fn may_see(state: &AppState, viewer: &User, id: ObjectId) -> ApiResult<bool> {
    if viewer.id == id {
        return Ok(true);
    }
    let shared = doc! { "members.user_id": { "$all": [viewer.id, id] } };
    Ok(state.db.orgs().find_one(shared).await?.is_some())
}
