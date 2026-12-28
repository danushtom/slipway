mod accounts;
mod attachments;
mod audit;
mod batch;
mod dashboards;
mod deploy;
mod discussion;
mod events;
mod export;
pub mod git_http;
mod hooks;
mod invitations;
mod items;
mod notifications;
pub mod oauth;
pub mod orgs;
mod overview;
mod own;
mod packages;
mod pages;
mod photos;
mod planning;
mod projects;
pub mod pulls;
mod queries;
mod ranking;
mod repos;
pub mod runner;
mod runs;
mod similar;
mod sprints;
pub mod sso;
mod tests;
mod tokens;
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
        .route(
            "/orgs/{org}/projects/{key}/runs/{number}/artifacts/{id}",
            get(runs::artifact),
        )
        .route("/runner/jobs/{id}/artifacts", put(runner::keep))
        .route(
            "/orgs/{org}/projects/{key}/files/{name}/{version}/{file}",
            get(packages::get_file).put(packages::put_file),
        )
        .route(
            "/orgs/{org}/projects/{key}/npm/{name}",
            get(packages::npm_about)
                .put(packages::npm_publish)
                // The contents arrive as text, which takes up a third more.
                .layer(DefaultBodyLimit::max(
                    packages::MAX_NPM / 3 * 4 + 1024 * 1024,
                )),
        )
        .route(
            "/orgs/{org}/projects/{key}/npm/{name}/-/{file}",
            get(packages::npm_download),
        )
        .route("/runner/jobs/{id}/artifacts/{file}", get(runner::input))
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
        .merge(crate::ai::routes())
        .route("/auth/signup", post(accounts::sign_up))
        .route("/auth/login", post(accounts::sign_in))
        .route("/auth/logout", post(accounts::sign_out))
        .route("/me", get(accounts::me).patch(accounts::update))
        .route("/me/password", post(accounts::change_password))
        .route("/runner/claim", post(runner::claim))
        .route("/runner/jobs/{id}/report", post(runner::report))
        .route("/runner/jobs/{id}/finish", post(runner::finish))
        .route(
            "/orgs/{org}/runners",
            get(deploy::runners).post(deploy::add_runner),
        )
        .route("/orgs/{org}/runners/{id}", delete(deploy::remove_runner))
        .route(
            "/orgs/{org}/projects/{key}/runs",
            get(runs::list).post(runs::create),
        )
        .route("/orgs/{org}/projects/{key}/runs/{number}", get(runs::show))
        .route(
            "/orgs/{org}/projects/{key}/runs/{number}/again",
            post(runs::again),
        )
        .route(
            "/orgs/{org}/projects/{key}/runs/{number}/stop",
            post(runs::stop),
        )
        .route(
            "/orgs/{org}/projects/{key}/runs/{number}/jobs/{job}/log",
            get(runs::log),
        )
        .route(
            "/orgs/{org}/projects/{key}/runs/{number}/jobs/{job}/decision",
            post(runs::decide),
        )
        .route(
            "/orgs/{org}/projects/{key}/environments",
            get(deploy::environments),
        )
        .route(
            "/orgs/{org}/projects/{key}/environments/{name}",
            put(deploy::set_environment).delete(deploy::remove_environment),
        )
        .route(
            "/orgs/{org}/projects/{key}/secrets",
            get(deploy::secrets).post(deploy::set_secret),
        )
        .route(
            "/orgs/{org}/projects/{key}/secrets/{name}",
            delete(deploy::remove_secret),
        )
        .route(
            "/orgs/{org}/projects/{key}/pages",
            get(pages::list).post(pages::create),
        )
        .route(
            "/orgs/{org}/projects/{key}/pages/search",
            get(pages::search),
        )
        .route(
            "/orgs/{org}/projects/{key}/pages/{id}",
            get(pages::show).patch(pages::update).delete(pages::remove),
        )
        .route(
            "/orgs/{org}/projects/{key}/pages/{id}/versions",
            get(pages::versions),
        )
        .route(
            "/orgs/{org}/projects/{key}/pages/{id}/versions/{rev}",
            get(pages::one_version),
        )
        .route(
            "/orgs/{org}/projects/{key}/tests",
            get(tests::cases).post(tests::create_case),
        )
        .route("/orgs/{org}/projects/{key}/tests/areas", get(tests::areas))
        .route(
            "/orgs/{org}/projects/{key}/tests/{number}",
            put(tests::update_case).delete(tests::remove_case),
        )
        .route(
            "/orgs/{org}/projects/{key}/test-runs",
            get(tests::test_runs).post(tests::create_run),
        )
        .route(
            "/orgs/{org}/projects/{key}/test-runs/{number}",
            get(tests::show_run)
                .patch(tests::update_run)
                .delete(tests::remove_run),
        )
        .route(
            "/orgs/{org}/projects/{key}/test-runs/{number}/results/{case}",
            put(tests::set_result),
        )
        .route(
            "/orgs/{org}/projects/{key}/packages",
            get(packages::list).delete(packages::remove),
        )
        .route("/settings", get(accounts::settings))
        .route("/legal", get(own::legal))
        .route("/mail/stop/{token}", post(own::stop_mail))
        .route("/me/agree", post(own::agree))
        .route("/me/leaving", get(own::leaving))
        .route("/me/delete", post(own::delete))
        .route("/me/export", get(own::export))
        .route("/auth/forgot", post(accounts::forgot_password))
        .route("/auth/reset", post(accounts::reset_password))
        .route("/auth/confirm", post(accounts::confirm))
        .route("/auth/sso/start", get(sso::start))
        .route("/auth/sso/callback", get(sso::callback))
        .route("/me/confirm", post(accounts::send_confirmation))
        .route("/orgs/{org}/audit", get(audit::list))
        .route(
            "/orgs/{org}/projects/{key}/hooks",
            get(hooks::list).post(hooks::create),
        )
        .route(
            "/orgs/{org}/projects/{key}/hooks/{id}",
            put(hooks::update).delete(hooks::remove),
        )
        .route(
            "/orgs/{org}/projects/{key}/hooks/{id}/ping",
            post(hooks::ping),
        )
        .route(
            "/orgs/{org}/projects/{key}/hooks/{id}/deliveries/{delivery}/again",
            post(hooks::again),
        )
        .route(
            "/orgs/{org}/projects/{key}/items/batch",
            // A batch can hold long descriptions and many comments.
            post(batch::apply).layer(DefaultBodyLimit::max(32 * 1024 * 1024)),
        )
        .route(
            "/orgs/{org}/projects/{key}/items/export",
            get(export::items),
        )
        .route(
            "/orgs/{org}/projects/{key}/search/export",
            post(export::found),
        )
        .route(
            "/orgs/{org}/projects/{key}/sprints/export",
            get(export::sprints),
        )
        .route(
            "/orgs/{org}/projects/{key}/tests/export",
            get(export::cases),
        )
        .route(
            "/orgs/{org}/projects/{key}/tests/batch",
            post(tests::batch).layer(DefaultBodyLimit::max(32 * 1024 * 1024)),
        )
        .route(
            "/orgs/{org}/projects/{key}/test-runs/{number}/export",
            get(export::results),
        )
        .route(
            "/orgs/{org}/projects/{key}/pages/export",
            get(export::pages),
        )
        .route("/orgs/{org}/projects/{key}/export", get(export::everything))
        .route("/orgs/{org}/audit/export", get(export::audit))
        .route("/orgs/{org}/members/export", get(export::members))
        .route("/me/tokens", get(tokens::list).post(tokens::create))
        .route("/me/tokens/{id}", delete(tokens::remove))
        .route("/me/connections", get(oauth::list))
        .route("/me/connections/{id}", delete(oauth::remove))
        .route("/oauth/register", post(oauth::register))
        .route("/oauth/ask", post(oauth::ask))
        .route("/oauth/decide", post(oauth::decide))
        .route("/oauth/token", post(oauth::token))
        .route("/oauth/revoke", post(oauth::revoke))
        .route(
            "/orgs/{org}/projects/{key}/repos",
            get(repos::list).post(repos::create),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}",
            get(repos::show).patch(repos::update).delete(repos::remove),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/versions",
            get(repos::versions),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/tree",
            get(repos::tree),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/file",
            get(repos::file),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/raw",
            get(repos::raw),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/commits",
            get(repos::commits),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/commits/{sha}",
            get(repos::commit),
        )
        .route(
            "/orgs/{org}/projects/{key}/items/{number}/code",
            get(repos::links),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/branches",
            post(repos::create_branch).delete(repos::delete_branch),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/compare",
            get(pulls::compare),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/pulls",
            get(pulls::list).post(pulls::create),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/pulls/{number}",
            get(pulls::show).patch(pulls::update),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/pulls/{number}/files",
            get(pulls::files),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/pulls/{number}/commits",
            get(pulls::commits),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/pulls/{number}/vote",
            post(pulls::vote),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/pulls/{number}/merge",
            post(pulls::merge),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/pulls/{number}/comments",
            get(pulls::comments).post(pulls::add_comment),
        )
        .route(
            "/orgs/{org}/projects/{key}/repos/{repo}/pulls/{number}/comments/{id}",
            patch(pulls::resolve).delete(pulls::remove_comment),
        )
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
        .route("/orgs/{org}/build-machines", put(orgs::use_build_machines))
        .route(
            "/orgs/{org}/members/{user}",
            patch(orgs::change_member).delete(orgs::remove_member),
        )
        .route(
            "/orgs/{org}/invitations",
            get(invitations::list).post(invitations::create),
        )
        .route("/orgs/{org}/invitations/{id}", delete(invitations::revoke))
        .route("/invitations/{token}", get(invitations::preview))
        .route("/invitations/{token}/accept", post(invitations::accept))
        .route("/orgs/{org}/overview", get(overview::show))
        .route("/orgs/{org}/projects/{key}/flow", get(overview::flow))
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
            "/orgs/{org}/projects/{key}/items/similar",
            get(similar::list),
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
pub fn text(value: &str, label: &str, min: usize, max: usize) -> ApiResult<String> {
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

pub fn object_id(value: &str, label: &str) -> ApiResult<ObjectId> {
    ObjectId::parse_str(value).map_err(|_| bad(format!("{label} is not a valid id.")))
}

/// The day it is, for the server. Where it matters, people say what their own clock says.
pub fn today() -> chrono::NaiveDate {
    chrono::Utc::now().date_naive()
}

pub fn iso(time: DateTime) -> String {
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
