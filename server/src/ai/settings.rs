//! Whether a company wants AI, which parts of it, and how much it used.

use axum::{Json, extract::State};
use chrono::Datelike;
use mongodb::bson::{doc, oid::ObjectId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    USE,
    claude::{Claude, Used},
    kit,
};
use crate::{
    AppState, audit,
    auth::{CurrentUser, Here, here},
    db::{Db, ORGS, Op, is_duplicate_key},
    error::{ApiError, ApiResult, bad},
    live,
    models::Org,
    routes::{Body, Path, today},
};

/// Everything is off until an admin turns it on, because what people ask about is then sent to
/// the company that makes the model.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    /// Parts that this company does not want.
    pub off: Vec<String>,
    /// Whether people may connect AI apps of their own.
    pub apps: bool,
}

impl Settings {
    /// Whether the company did not turn this part off.
    pub fn wants(&self, part: &str) -> bool {
        !self.off.iter().any(|off| off == part)
    }
}

/// The key of the assistant itself among the parts.
pub const ASSISTANT: &str = "assistant";

/// A part that can be turned on and off by itself.
pub struct Part {
    pub key: &'static str,
    pub name: &'static str,
    pub about: &'static str,
}

fn month() -> String {
    let today = today();
    format!("{}-{:02}", today.year(), today.month())
}

/// Less than this is not enough to find out whether it is of any use.
const LEAST: i64 = 20;

/// How many answers the company can have in a month: so many for each person, shared by all.
pub fn most(org: &Org) -> i64 {
    (kit::answers(org.plan) * kit::people(org)).max(LEAST)
}

async fn used(db: &Db, org_id: ObjectId) -> ApiResult<i64> {
    let this = doc! { "org_id": org_id, "month": month() };
    let found = db.records(USE).find_one(this).await?;
    Ok(found.map_or(0, |found| found.get_i64("answers").unwrap_or_default()))
}

/// Notes what an answer took. `counts` is false for what belongs to an answer already noted.
pub async fn note(db: &Db, org_id: ObjectId, used: Used, counts: bool) -> ApiResult<()> {
    let this = doc! { "org_id": org_id, "month": month() };
    let more = doc! { "$inc": {
        "answers": i64::from(counts), "fresh": used.fresh, "written": used.written,
        "cached": used.cached, "out": used.out,
    } };
    let all = db.records(USE);
    let add = || {
        all.update_one(this.clone(), more.clone())
            .upsert(true)
            .into_future()
    };
    match add().await {
        // Someone else had the first answer of the month at the same moment.
        Err(e) if is_duplicate_key(&e) => add().await?,
        other => other?,
    };
    Ok(())
}

/// Lets a question through if the company has AI, wants this part of it, and has answers left.
pub async fn ready(state: &AppState, here: &Here, part: &str) -> ApiResult<std::sync::Arc<Claude>> {
    let Some(claude) = &state.ai.claude else {
        return Err(ApiError::Unavailable("AI is not set up on this server."));
    };
    let settings = &here.org.ai;
    if !settings.on || !settings.wants(part) {
        return Err(ApiError::Forbidden(
            "This is turned off here. An admin can turn it on in Settings, AI.",
        ));
    }
    if used(&state.db, here.org.id).await? >= most(&here.org) {
        return Err(ApiError::PlanLimit(
            "All AI answers of this month are used up. There are new ones on the 1st, and more \
             with a larger plan."
                .into(),
        ));
    }
    Ok(claude.clone())
}

fn view(state: &AppState, here: &Here, used: i64) -> Value {
    let settings = &here.org.ai;
    let parts = kit::parts();
    let parts: Vec<Value> = parts
        .iter()
        .map(|part| json!({ "key": part.key, "name": part.name, "about": part.about, "on": settings.wants(part.key) }))
        .collect();
    json!({
        // Without a key on the server nobody can turn it on.
        "ready": state.ai.claude.is_some(),
        "on": settings.on,
        "apps": settings.apps,
        "parts": parts,
        "used": used,
        "most": most(&here.org),
        "can_change": kit::may_change(here),
        "examples": kit::examples(here),
        "address": format!("{}/mcp", state.mail.base),
    })
}

pub async fn show(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    let here = here(&state.db, user, &slug).await?;
    let used = used(&state.db, here.org.id).await?;
    Ok(Json(view(&state, &here, used)))
}

pub async fn change(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(slug): Path<String>,
    Body(mut wanted): Body<Settings>,
) -> ApiResult<Json<Value>> {
    let mut here = here(&state.db, user, &slug).await?;
    if !kit::may_change(&here) {
        return Err(ApiError::Forbidden("Only an admin can change this."));
    }
    let parts = kit::parts();
    if let Some(other) = wanted
        .off
        .iter()
        .find(|off| !parts.iter().any(|part| part.key == *off))
    {
        return Err(bad(format!("There is no part called {other}.")));
    }
    wanted.off.sort();
    wanted.off.dedup();
    let before = &here.org.ai;
    let mut notes = Vec::new();
    for (was, is, name) in [
        (before.on, wanted.on, "ai"),
        (before.apps, wanted.apps, "ai_apps"),
    ] {
        if was != is {
            let action = format!("{name}.{}", if is { "on" } else { "off" });
            notes.push(audit::note(here.org.id, &here.user, &action, ""));
        }
    }
    if before.off != wanted.off {
        let left: Vec<&str> = parts
            .iter()
            .filter(|part| wanted.wants(part.key))
            .map(|part| part.name)
            .collect();
        notes.push(audit::note(
            here.org.id,
            &here.user,
            "ai.parts",
            left.join(", "),
        ));
    }
    let set = doc! { "$set": { "ai": mongodb::bson::to_bson(&wanted)? } };
    let mut ops = vec![
        Op::UpdateOne(ORGS, doc! { "_id": here.org.id }, set),
        live::org_changed(here.org.id),
    ];
    ops.extend(notes);
    state.db.write_all(&ops).await?;
    here.org.ai = wanted;
    let used = used(&state.db, here.org.id).await?;
    Ok(Json(view(&state, &here, used)))
}
