pub mod ai;
pub mod audit;
pub mod auth;
pub mod code;
pub mod config;
pub mod db;
pub mod error;
pub mod git;
pub mod hooks;
pub mod hosted;
pub mod leaving;
pub mod ledger;
pub mod legal;
pub mod limiter;
pub mod live;
pub mod mail;
pub mod mcp;
pub mod models;
pub mod notify;
pub mod pipeline;
pub mod plans;
pub mod query;
pub mod routes;
pub mod runs;
pub mod sheet;
pub mod store;
pub mod vault;
pub mod workflow;

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use axum::{
    Extension, Router,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, header},
    middleware::{self, Next},
    response::Response,
};
use tokio::sync::{Notify, OnceCell};
use tower_http::{
    compression::{CompressionLayer, DefaultPredicate, Predicate, predicate::NotForContentType},
    services::{ServeDir, ServeFile},
    trace::{DefaultOnResponse, TraceLayer},
};
use tracing::Level;

use crate::{
    ai::Ai,
    config::{Config, SsoConfig},
    db::Db,
    git::Git,
    legal::Legal,
    limiter::Limiter,
    live::Hub,
    mail::Mailer,
    routes::sso::Discovery,
    vault::Vault,
};

/// Scripts load only from this server, and no other site may frame the app. Inline styles are
/// allowed because the interface components position menus with them.
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; \
    style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
    object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

const PERMISSIONS: &str = "camera=(), microphone=(), geolocation=(), payment=(), usb=(), \
    display-capture=(), browsing-topics=()";

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub limiter: Arc<Limiter>,
    pub hub: Arc<Hub>,
    pub git: Arc<Git>,
    pub vault: Arc<Vault>,
    /// Wakes runners that wait for a job.
    pub work: Arc<Notify>,
    pub mail: Arc<Mailer>,
    pub sso: Option<Arc<Sso>>,
    pub sso_client: reqwest::Client,
    /// Makes the calls of webhooks, and `hook_work` says that there are some to make.
    pub web: reqwest::Client,
    pub hook_work: Arc<Notify>,
    pub private_hooks: bool,
    pub rate_limit: u32,
    pub open_sign_up: bool,
    pub passwords: bool,
    pub secure_cookie: bool,
    pub plan_changes: bool,
    /// Who runs the server and on what terms, where they said so.
    pub legal: Option<Arc<Legal>>,
    pub ai: Arc<Ai>,
}

/// Single sign-on, with what the service said about itself once that was asked.
pub struct Sso {
    pub config: SsoConfig,
    pub discovery: OnceCell<Discovery>,
}

impl std::ops::Deref for Sso {
    type Target = SsoConfig;

    fn deref(&self) -> &SsoConfig {
        &self.config
    }
}

impl AppState {
    /// Starts what the server does by itself, apart from answering requests.
    pub fn start_work(&self) {
        tokio::spawn(runs::watch(self.clone()));
        tokio::spawn(mail::watch(self.clone()));
        tokio::spawn(hooks::listen(self.clone()));
        tokio::spawn(hooks::deliver(self.clone()));
    }

    pub fn new(db: Db, config: &Config) -> Result<Self, String> {
        let folder = |e: std::io::Error| {
            format!(
                "Could not use the data folder {}: {e}",
                config.data_dir.display()
            )
        };
        if let Some(sso) = &config.sso {
            // Over plain HTTP anyone in between could sign in as anyone.
            let here = ["http://127.0.0.1", "http://localhost"];
            let safe = sso.issuer.starts_with("https://");
            if !safe && !here.iter().any(|start| sso.issuer.starts_with(start)) {
                return Err("SLIPWAY_SSO_ISSUER must start with https://".into());
            }
        }
        let sso_client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build();
        let legal = Legal::new(config)?;
        Ok(Self {
            mail: Arc::new(Mailer::new(config, legal.as_ref())?),
            legal: legal.map(Arc::new),
            ai: Arc::new(Ai::new(config)?),
            sso: config.sso.clone().map(|config| {
                Arc::new(Sso {
                    config,
                    discovery: OnceCell::new(),
                })
            }),
            sso_client: sso_client.map_err(|e| e.to_string())?,
            web: hooks::client(config.private_hooks)?,
            hook_work: Arc::default(),
            private_hooks: config.private_hooks,
            rate_limit: config.rate_limit,
            open_sign_up: config.open_sign_up,
            passwords: config.passwords,
            db,
            limiter: Arc::default(),
            hub: Arc::default(),
            git: Arc::new(Git::new(&config.data_dir).map_err(folder)?),
            vault: Arc::new(
                Vault::open(&config.data_dir, config.secret_key.as_deref()).map_err(folder)?,
            ),
            work: Arc::default(),
            secure_cookie: config.secure_cookie,
            plan_changes: config.plan_changes,
        })
    }
}

pub fn app(state: AppState, config: &Config) -> Router {
    // Unknown paths return index.html so links into the web interface survive a reload. A
    // missing file under /assets is a real 404, not a page.
    let index = ServeFile::new(config.web_dir.join("index.html"));
    let web = ServeDir::new(&config.web_dir).fallback(index);
    let assets = ServeDir::new(config.web_dir.join("assets"));
    let behind_proxy = config.behind_proxy;
    let trace = TraceLayer::new_for_http()
        .make_span_with(|request: &Request| {
            let path = loggable(request.uri().path());
            tracing::info_span!("request", method = %request.method(), path)
        })
        .on_response(DefaultOnResponse::new().level(Level::INFO));

    // The assistant and AI apps reach the same API, but from the inside.
    let inner = routes::router().with_state(state.clone());

    Router::new()
        .nest("/api", routes::router())
        .nest("/git", routes::git_http::router())
        .nest("/.well-known", routes::oauth::well_known())
        .merge(mcp::router())
        .nest_service("/assets", assets)
        .fallback_service(web)
        .layer(Extension(ai::Api(inner)))
        .layer(middleware::from_fn(auth::reject_cross_origin_writes))
        .layer(middleware::from_fn_with_state(state.clone(), add_headers))
        // What Git sends is compressed already, and so are ZIP files.
        .layer(
            CompressionLayer::new().compress_when(
                DefaultPredicate::new()
                    .and(NotForContentType::const_new("application/x-git"))
                    .and(NotForContentType::const_new("application/zip")),
            ),
        )
        .layer(trace)
        .layer(middleware::from_fn(
            move |mut request: Request, next: Next| {
                if behind_proxy && let Some(address) = forwarded_for(request.headers()) {
                    request.extensions_mut().insert(ConnectInfo(address));
                }
                next.run(request)
            },
        ))
        .with_state(state)
}

/// Where a request came from, according to the proxy. Only the last entry was added by the
/// proxy itself; anything before it could be made up.
fn forwarded_for(headers: &HeaderMap) -> Option<SocketAddr> {
    let list = headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()?
        .to_str()
        .ok()?;
    let ip: IpAddr = list.rsplit(',').next()?.trim().parse().ok()?;
    Some(SocketAddr::new(ip, 0))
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
    let is_api = path.starts_with("/api") || path == "/mcp";
    let is_asset = path.starts_with("/assets/");
    let mut response = next.run(request).await;
    let found = response.status().is_success();
    let headers = response.headers_mut();
    let mut set = |name, value| headers.insert(name, HeaderValue::from_static(value));
    set(header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY);
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(header::REFERRER_POLICY, "same-origin");
    // Nothing here needs any of these, and nobody else may show or load what is ours.
    set(HeaderName::from_static("permissions-policy"), PERMISSIONS);
    set(
        HeaderName::from_static("cross-origin-resource-policy"),
        "same-origin",
    );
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
    use super::*;

    #[test]
    fn only_the_proxys_own_word_counts() {
        let mut headers = HeaderMap::new();
        assert_eq!(forwarded_for(&headers), None);
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("1.1.1.1, 203.0.113.9"),
        );
        let ip = forwarded_for(&headers).map(|address| address.ip().to_string());
        assert_eq!(ip.as_deref(), Some("203.0.113.9"));
        headers.insert("x-forwarded-for", HeaderValue::from_static("nonsense"));
        assert_eq!(forwarded_for(&headers), None);
    }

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
