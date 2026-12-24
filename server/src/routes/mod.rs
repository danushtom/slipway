mod accounts;
mod attachments;
mod dashboards;
mod discussion;
mod events;
mod invitations;
mod items;
mod notifications;
mod orgs;
mod photos;
mod planning;
mod projects;
mod queries;
mod ranking;
mod sprints;
mod workflow;

use std::time::Duration;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRequest, FromRequestParts, State},
    http::StatusCode,
    routing::{delete, get, patch, post, put},
};
use mongodb::bson::{DateTime, oid::ObjectId};
use serde::Serialize;
use serde_json::{Value, json};
use tower_http::timeout::TimeoutLayer;

use crate::{
    AppState,
    error::{ApiError, ApiResult, bad},
};

/// Gives up on a request after this many seconds.
fn within(seconds: u64) -> TimeoutLayer {
    TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(seconds))
}

pub fn router() -> Router<AppState> {
    // A large file on a slow connection takes a while.
    let files = Router::new()
        .route(
            "/orgs/{org}/projects/{key}/items/{number}/attachments",
            get(attachments::list).post(attachments::upload),
        )
        .route(
            "/orgs/{org}/projects/{key}/attachments/{id}",
            get(attachments::download).delete(attachments::remove),
        )
        .layer(within(15 * 60));
    let rest = Router::new()
        .route("/events", get(events::stream))
        .route("/notifications", get(notifications::list))
        .route("/notifications/read", post(notifications::mark_read))
        .route(
            "/orgs/{org}/projects/{key}/items/{number}/follow",
            put(items::follow).delete(items::unfollow),
        )
        .route(
            "/orgs/{org}/projects/{key}/sprints/{id}/burndown",
            get(sprints::burndown),
        )
        .route("/health", get(health))
        .route("/auth/signup", post(accounts::sign_up))
        .route("/auth/login", post(accounts::sign_in))
        .route("/auth/logout", post(accounts::sign_out))
        .route("/me", get(accounts::me).patch(accounts::rename))
        .route("/me/password", post(accounts::change_password))
        .route(
            "/me/photo",
            put(photos::upload)
                .delete(photos::remove)
                .layer(DefaultBodyLimit::max(photos::MAX_BYTES)),
        )
        .route("/users/{id}/photo", get(photos::show))
        .route("/orgs", get(orgs::list).post(orgs::create))
        .route(
            "/orgs/{org}",
            get(orgs::show).patch(orgs::update).delete(orgs::remove),
        )
        .route("/orgs/{org}/plan", put(orgs::change_plan))
        .route(
            "/orgs/{org}/members/{user}",
            patch(orgs::change_role).delete(orgs::remove_member),
        )
        .route(
            "/orgs/{org}/invitations",
            get(invitations::list).post(invitations::create),
        )
        .route("/orgs/{org}/invitations/{id}", delete(invitations::revoke))
        .route("/invitations/{token}", get(invitations::preview))
        .route("/invitations/{token}/accept", post(invitations::accept))
        .route(
            "/orgs/{org}/projects",
            get(projects::list).post(projects::create),
        )
        .route(
            "/orgs/{org}/projects/{key}",
            get(projects::show)
                .patch(projects::update)
                .delete(projects::remove),
        )
        .route(
            "/orgs/{org}/projects/{key}/sprints/velocity",
            get(planning::velocity),
        )
        .route(
            "/orgs/{org}/projects/{key}/sprints/{id}/capacity",
            get(planning::capacity).put(planning::set_capacity),
        )
        .route(
            "/orgs/{org}/projects/{key}/queries",
            get(queries::list).post(queries::create),
        )
        .route(
            "/orgs/{org}/projects/{key}/queries/{id}",
            put(queries::update).delete(queries::remove),
        )
        .route("/orgs/{org}/projects/{key}/search", post(queries::run))
        .route(
            "/orgs/{org}/projects/{key}/breakdown",
            post(queries::breakdown),
        )
        .route(
            "/orgs/{org}/projects/{key}/dashboards",
            get(dashboards::list).post(dashboards::create),
        )
        .route(
            "/orgs/{org}/projects/{key}/dashboards/{id}",
            put(dashboards::update).delete(dashboards::remove),
        )
        .route(
            "/orgs/{org}/projects/{key}/states",
            put(workflow::set_states),
        )
        .route(
            "/orgs/{org}/projects/{key}/fields",
            put(workflow::set_fields),
        )
        .route(
            "/orgs/{org}/projects/{key}/members",
            post(projects::add_member),
        )
        .route(
            "/orgs/{org}/projects/{key}/members/{user}",
            patch(projects::change_role).delete(projects::remove_member),
        )
        .route(
            "/orgs/{org}/projects/{key}/sprints",
            get(sprints::list).post(sprints::create),
        )
        .route(
            "/orgs/{org}/projects/{key}/sprints/progress",
            get(sprints::progress),
        )
        .route(
            "/orgs/{org}/projects/{key}/sprints/{id}",
            patch(sprints::update).delete(sprints::remove),
        )
        .route(
            "/orgs/{org}/projects/{key}/items",
            get(items::list).post(items::create),
        )
        .route(
            "/orgs/{org}/projects/{key}/items/{number}",
            get(items::show).patch(items::update).delete(items::remove),
        )
        .route(
            "/orgs/{org}/projects/{key}/items/{number}/move",
            post(items::reposition),
        )
        .route(
            "/orgs/{org}/projects/{key}/items/{number}/comments",
            get(discussion::comments).post(discussion::add_comment),
        )
        .route(
            "/orgs/{org}/projects/{key}/items/{number}/activity",
            get(discussion::activity),
        )
        .layer(within(30));
    Router::new()
        .merge(files)
        .merge(rest)
        .fallback(|| async { ApiError::NotFound("No such API endpoint.") })
        .method_not_allowed_fallback(|| async { ApiError::MethodNotAllowed })
}

/// For uptime checks: confirms that the server can reach its database.
async fn health(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    state.db.ping().await?;
    Ok(Json(json!({ "status": "ok" })))
}

// The three extractors below do what axum's own do, but bad input produces the same JSON
// error shape as everything else.

#[derive(FromRequest)]
#[from_request(via(axum::Json), rejection(ApiError))]
pub struct Body<T>(pub T);

#[derive(FromRequestParts)]
#[from_request(via(axum::extract::Path), rejection(ApiError))]
pub struct Path<T>(pub T);

#[derive(FromRequestParts)]
#[from_request(via(axum::extract::Query), rejection(ApiError))]
pub struct Query<T>(pub T);

/// One page of a longer list. Pass `next` back as `after` to get the page that follows.
#[derive(Serialize)]
pub struct Page<T> {
    items: Vec<T>,
    next: Option<String>,
}

/// Turns `limit + 1` fetched rows into a page: the extra row only shows that more follow.
fn cut_page<T>(rows: &mut Vec<T>, limit: usize, cursor: impl Fn(&T) -> String) -> Option<String> {
    if rows.len() <= limit {
        return None;
    }
    rows.truncate(limit);
    rows.last().map(cursor)
}

/// Trims text and checks its length in characters.
fn text(value: &str, label: &str, min: usize, max: usize) -> ApiResult<String> {
    let value = value.trim();
    let length = value.chars().count();
    if length < min {
        return Err(bad(if min == 1 {
            format!("{label} is required.")
        } else {
            format!("{label} must be at least {min} characters.")
        }));
    }
    if length > max {
        return Err(bad(format!("{label} must be at most {max} characters.")));
    }
    Ok(value.to_owned())
}

fn object_id(value: &str, label: &str) -> ApiResult<ObjectId> {
    ObjectId::parse_str(value).map_err(|_| bad(format!("{label} is not a valid id.")))
}

fn iso(time: DateTime) -> String {
    time.try_to_rfc3339_string().unwrap_or_default()
}

/// Makes text match only itself in a search pattern.
pub fn escape_regex(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for c in input.chars() {
        if c.is_ascii_punctuation() {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// A time zone comes from outside, so one MongoDB does not know is a mistake in the request.
fn zone_error(error: mongodb::error::Error) -> ApiError {
    match &*error.kind {
        mongodb::error::ErrorKind::Command(c) if c.code == 40485 => {
            bad("That time zone is not known.")
        }
        _ => error.into(),
    }
}
