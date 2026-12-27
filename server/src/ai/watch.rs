//! Things that look unusual and are worth a look. Plain rules find them, so this works without
//! AI and costs nothing; the assistant can then help to find out more.

use axum::{Extension, Json, extract::State};
use serde::Serialize;

use super::{
    Api,
    door::{Acting, Door, Via},
    kit,
};
use crate::{
    AppState,
    auth::{CurrentUser, here},
    error::ApiResult,
    routes::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Something is probably wrong.
    Alarm,
    /// Worth knowing.
    Look,
}

/// Something that stands out.
#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub level: Level,
    pub title: String,
    /// Why it stands out, with the figures.
    pub why: String,
    /// Where to look, within the company.
    pub to: String,
    /// What to ask the assistant about it.
    pub ask: String,
}

/// More than this nobody reads.
const MOST: usize = 12;

pub async fn show(
    State(state): State<AppState>,
    Extension(Api(api)): Extension<Api>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
) -> ApiResult<Json<Vec<Finding>>> {
    let here = here(&state.db, user, &slug).await?;
    let acting = Acting::new(here.user.clone(), Via::Assistant, false);
    let door = Door::new(api, acting, state.mail.base.clone());
    let mut found = kit::unusual(&state, &here, &door).await?;
    found.sort_by_key(|finding| finding.level);
    found.truncate(MOST);
    Ok(Json(found))
}
