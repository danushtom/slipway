use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{Binary, DateTime, doc, oid::ObjectId, spec::BinarySubtype};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Body, Path, iso, object_id};
use crate::{
    AppState, audit,
    auth::{CurrentUser, new_token, project_for},
    db::{DELIVERIES, HOOKS, Op},
    error::{ApiError, ApiResult, bad},
    hooks::{add, check_url, to_store},
    models::{Delivery, DeliveryStatus, Hook, Project, Role, User},
};

const MAX_HOOKS: u64 = 20;
const MISSING: ApiError = ApiError::NotFound("Webhook not found.");
/// What a hook can be told about.
const EVENTS: [&str; 8] = [
    "item", "comment", "sprint", "code", "run", "page", "test", "package",
];

#[derive(Serialize)]
pub struct DeliveryView {
    id: String,
    event: String,
    status: DeliveryStatus,
    tries: i32,
    answer: Option<String>,
    at: String,
}

#[derive(Serialize)]
pub struct HookView {
    id: String,
    url: String,
    events: Vec<String>,
    active: bool,
    /// The last ones, newest first.
    deliveries: Vec<DeliveryView>,
}

#[derive(Serialize)]
pub struct NewHookView {
    id: String,
    /// Signs every call. Shown this once.
    secret: String,
}

#[derive(Deserialize)]
pub struct HookInput {
    url: String,
    events: Vec<String>,
    #[serde(default = "yes")]
    active: bool,
}

fn yes() -> bool {
    true
}

impl HookInput {
    fn check(self, state: &AppState) -> ApiResult<Self> {
        if self.events.is_empty() || !self.events.iter().all(|e| EVENTS.contains(&e.as_str())) {
            return Err(bad("Choose what it should be told about."));
        }
        Ok(Self {
            url: check_url(&self.url, state.private_hooks)?,
            ..self
        })
    }
}

type ProjectAddress = Path<(String, String)>;
type HookAddress = Path<(String, String, String)>;

async fn find(state: &AppState, project: &Project, id: &str) -> ApiResult<Hook> {
    let filter = doc! { "_id": object_id(id, "Webhook")?, "project_id": project.id };
    state.db.hooks().find_one(filter).await?.ok_or(MISSING)
}

async fn admin(state: &AppState, user: &User, org: &str, key: &str) -> ApiResult<Project> {
    project_for(&state.db, user, org, key, Role::Admin).await
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
) -> ApiResult<Json<Vec<HookView>>> {
    let project = admin(&state, &user, &org, &key).await?;
    let filter = doc! { "project_id": project.id };
    let hooks = state
        .db
        .hooks()
        .find(filter)
        .sort(doc! { "_id": 1 })
        .await?;
    let hooks: Vec<Hook> = hooks.try_collect().await?;
    let mut views = Vec::new();
    for hook in hooks {
        let (filter, newest) = (doc! { "hook_id": hook.id }, doc! { "at": -1 });
        let last = state
            .db
            .deliveries()
            .find(filter)
            .sort(newest)
            .limit(10)
            .await?;
        let last: Vec<Delivery> = last.try_collect().await?;
        let view = |d: Delivery| DeliveryView {
            id: d.id,
            event: d.event,
            status: d.status,
            tries: d.tries,
            answer: d.answer,
            at: iso(d.at),
        };
        views.push(HookView {
            id: hook.id.to_hex(),
            url: hook.url,
            events: hook.events,
            active: hook.active,
            deliveries: last.into_iter().map(view).collect(),
        });
    }
    Ok(Json(views))
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): ProjectAddress,
    Body(input): Body<HookInput>,
) -> ApiResult<(StatusCode, Json<NewHookView>)> {
    let project = admin(&state, &user, &org, &key).await?;
    let input = input.check(&state)?;
    let all = doc! { "project_id": project.id };
    if state.db.hooks().count_documents(all).await? >= MAX_HOOKS {
        return Err(bad(format!(
            "A project can have at most {MAX_HOOKS} webhooks."
        )));
    }
    let (id, secret) = (ObjectId::new(), new_token());
    let bytes = state.vault.lock(&secret, &id.to_hex())?;
    let hook = Hook {
        id,
        project_id: project.id,
        secret: Binary {
            subtype: BinarySubtype::Generic,
            bytes,
        },
        url: input.url,
        events: input.events,
        active: input.active,
        created_at: DateTime::now(),
    };
    state
        .db
        .write_all(&[
            Op::Insert(HOOKS, to_store(&hook)?),
            audit::note(
                project.org_id,
                &user,
                "hook.added",
                format!("{} in {}", hook.url, project.key),
            ),
        ])
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(NewHookView {
            id: id.to_hex(),
            secret,
        }),
    ))
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): HookAddress,
    Body(input): Body<HookInput>,
) -> ApiResult<StatusCode> {
    let project = admin(&state, &user, &org, &key).await?;
    let hook = find(&state, &project, &id).await?;
    let input = input.check(&state)?;
    let set = doc! { "url": &input.url, "events": input.events, "active": input.active };
    state
        .db
        .write_all(&[
            Op::UpdateOne(HOOKS, doc! { "_id": hook.id }, doc! { "$set": set }),
            audit::note(
                project.org_id,
                &user,
                "hook.changed",
                format!("{} in {}", input.url, project.key),
            ),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): HookAddress,
) -> ApiResult<StatusCode> {
    let project = admin(&state, &user, &org, &key).await?;
    let hook = find(&state, &project, &id).await?;
    state
        .db
        .write_all(&[
            Op::DeleteOne(HOOKS, doc! { "_id": hook.id }),
            Op::DeleteMany(DELIVERIES, doc! { "hook_id": hook.id }),
            audit::note(
                project.org_id,
                &user,
                "hook.removed",
                format!("{} in {}", hook.url, project.key),
            ),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sends something that only says that it works.
pub async fn ping(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id)): HookAddress,
) -> ApiResult<StatusCode> {
    let project = admin(&state, &user, &org, &key).await?;
    let hook = find(&state, &project, &id).await?;
    let body = json!({ "event": "ping", "organisation": org, "project": project.key });
    let id = format!("{}:{}", hook.id, ObjectId::new());
    add(&state, &hook, id, "ping", body.to_string()).await?;
    state.hook_work.notify_one();
    Ok(StatusCode::ACCEPTED)
}

/// Tries a delivery once more.
pub async fn again(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, id, delivery)): Path<(String, String, String, String)>,
) -> ApiResult<StatusCode> {
    let project = admin(&state, &user, &org, &key).await?;
    let hook = find(&state, &project, &id).await?;
    let this = doc! { "_id": delivery, "hook_id": hook.id };
    let set = doc! { "$set": { "status": "waiting", "next_at": DateTime::now(), "tries": 0 } };
    if state
        .db
        .deliveries()
        .update_one(this, set)
        .await?
        .matched_count
        == 0
    {
        return Err(ApiError::NotFound("Delivery not found."));
    }
    state.hook_work.notify_one();
    Ok(StatusCode::ACCEPTED)
}
