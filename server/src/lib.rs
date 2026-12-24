pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod ledger;
pub mod limiter;
pub mod live;
pub mod models;
pub mod notify;
pub mod plans;
pub mod query;
pub mod routes;
pub mod workflow;

use std::sync::Arc;

use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderValue, header},
    middleware::{self, Next},
    response::Response,
};
use tower_http::{
    compression::CompressionLayer,
    services::{ServeDir, ServeFile},
    trace::{DefaultOnResponse, TraceLayer},
};
use tracing::Level;

use crate::{config::Config, db::Db, limiter::Limiter, live::Hub};

/// Scripts load only from this server, and no other site may frame the app. Inline styles are
/// allowed because the interface components position menus with them.
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; \
    style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
    object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub limiter: Arc<Limiter>,
    pub hub: Arc<Hub>,
    pub secure_cookie: bool,
    pub plan_changes: bool,
}

pub fn app(db: Db, config: &Config, hub: Arc<Hub>) -> Router {
    let state = AppState {
        db,
        limiter: Arc::default(),
        hub,
        secure_cookie: config.secure_cookie,
        plan_changes: config.plan_changes,
    };
    // Unknown paths return index.html so links into the web interface survive a reload. A
    // missing file under /assets is a real 404, not a page.
    let index = ServeFile::new(config.web_dir.join("index.html"));
    let web = ServeDir::new(&config.web_dir).fallback(index);
    let assets = ServeDir::new(config.web_dir.join("assets"));
    let trace = TraceLayer::new_for_http()
        .make_span_with(|request: &Request| {
            let path = loggable(request.uri().path());
            tracing::info_span!("request", method = %request.method(), path)
        })
        .on_response(DefaultOnResponse::new().level(Level::INFO));

    Router::new()
        .nest("/api", routes::router())
        .nest_service("/assets", assets)
        .fallback_service(web)
        .layer(middleware::from_fn(auth::reject_cross_origin_writes))
        .layer(middleware::from_fn_with_state(state.clone(), add_headers))
        .layer(CompressionLayer::new())
        .layer(trace)
        .with_state(state)
}

/// An address as it goes into the log. Invitation links hold a secret, so long tokens are
/// left out, and so are query strings, which hold what people search for.
fn loggable(path: &str) -> String {
    let is_token = |part: &str| part.len() >= 32 && part.chars().all(|c| c.is_ascii_hexdigit());
    let parts = path
        .split('/')
        .map(|part| if is_token(part) { "[secret]" } else { part });
    parts.collect::<Vec<_>>().join("/")
}

async fn add_headers(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let (is_api, is_asset) = (path.starts_with("/api"), path.starts_with("/assets/"));
    let mut response = next.run(request).await;
    let found = response.status().is_success();
    let headers = response.headers_mut();
    let mut set = |name, value| headers.insert(name, HeaderValue::from_static(value));
    set(header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY);
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(header::REFERRER_POLICY, "same-origin");
    if state.secure_cookie {
        set(header::STRICT_TRANSPORT_SECURITY, "max-age=31536000");
    }
    // Built files carry a hash in their name, so they never change. Pages are checked every
    // time, and project data is not kept on disk by the browser at all.
    let caching = match (is_api, is_asset && found) {
        (true, _) => "no-store",
        (_, true) => "public, max-age=31536000, immutable",
        _ => "no-cache",
    };
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static(caching));
    response
}

#[cfg(test)]
mod tests {
    use super::loggable;

    #[test]
    fn invitation_links_stay_out_of_the_log() {
        let token = "0123456789abcdef".repeat(4);
        assert_eq!(
            loggable(&format!("/api/invitations/{token}/accept")),
            "/api/invitations/[secret]/accept"
        );
        assert_eq!(loggable(&format!("/join/{token}")), "/join/[secret]");
        let ordinary = "/api/orgs/acme/projects/WEB/items/12";
        assert_eq!(loggable(ordinary), ordinary);
    }
}
