//! The assistant and the help inside pages. Both work through this app's own API as the person who
//! asks, with the same tools as the AI apps that people connect, so every check that holds for
//! people holds for them too.
//!
//! `chat`, `claude`, `draft`, `settings` and `watch` are the same in all apps of the family.

pub mod chat;
pub mod claude;
pub mod door;
pub mod draft;
pub mod kit;
pub mod settings;
pub mod tools;
pub mod watch;

use std::sync::Arc;

use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};
use mongodb::{IndexModel, bson::doc, options::IndexOptions};

use crate::{AppState, config::Config};

/// What the server needs for it.
pub struct Ai {
    /// Without a key there is no assistant and no help in pages. AI apps can still connect.
    pub claude: Option<Arc<claude::Claude>>,
}

impl Ai {
    pub fn new(config: &Config) -> Result<Self, String> {
        let claude = config.ai.as_ref().map(claude::Claude::new).transpose()?;
        Ok(Self {
            claude: claude.map(Arc::new),
        })
    }
}

/// The app's own API, for tools to call without going through the network.
#[derive(Clone)]
pub struct Api(pub Router);

/// What belongs under `/api`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/orgs/{org}/ai", get(settings::show).put(settings::change))
        .route("/orgs/{org}/ai/ask", post(chat::ask))
        .route("/orgs/{org}/ai/chats", get(chat::list))
        .route(
            "/orgs/{org}/ai/chats/{id}",
            get(chat::show).delete(chat::remove),
        )
        .route("/orgs/{org}/ai/chats/{id}/decide", post(chat::decide))
        .route(
            "/orgs/{org}/ai/draft",
            post(draft::write).layer(DefaultBodyLimit::max(12 * 1024 * 1024)),
        )
        .route("/orgs/{org}/watch", get(watch::show))
}

/// People could connect AI apps before organisations could forbid it, so that is open unless an
/// admin closes it. Everything that sends something to an AI by itself is off.
pub fn settings_at_first() -> settings::Settings {
    settings::Settings {
        apps: true,
        ..Default::default()
    }
}

/// Conversations. They are nobody's business but the person's who had them.
pub const CHATS: &str = "ai_chats";
/// How much an organisation used in a month.
pub const USE: &str = "ai_use";

pub fn indexes() -> Vec<(&'static str, Vec<IndexModel>)> {
    let with = |keys, options| IndexModel::builder().keys(keys).options(options).build();
    let theirs = doc! { "user_id": 1, "org_id": 1, "touched_at": -1 };
    let at_once = IndexOptions::builder().expire_after(std::time::Duration::ZERO);
    let unique = IndexOptions::builder().unique(true).build();
    vec![
        (
            CHATS,
            vec![
                IndexModel::builder().keys(theirs).build(),
                with(doc! { "expires_at": 1 }, at_once.build()),
            ],
        ),
        (USE, vec![with(doc! { "org_id": 1, "month": 1 }, unique)]),
    ]
}
