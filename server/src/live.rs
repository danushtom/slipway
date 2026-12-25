//! Live updates. Every change writes a small note to `events` in the same transaction, and a
//! MongoDB change stream passes the notes on to connected browsers. A note says only that
//! something changed. Browsers then fetch it the normal way, which checks access, so nothing
//! private can leak through here.

use std::time::Duration;

use futures_util::StreamExt;
use mongodb::bson::{DateTime, Document, doc, oid::ObjectId};
use serde::{Deserialize, Serialize};
use tokio::sync::{OnceCell, broadcast, watch};

use crate::{
    db::{Db, EVENTS, EventStream, Op},
    error::ApiResult,
};

/// Notes a slow connection may fall behind by before it is told to fetch everything again.
const BACKLOG: usize = 1024;
const RETRY: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Topic {
    Item,
    Comment,
    Sprint,
    Query,
    Dashboard,
    Code,
    Run,
    Page,
    Test,
    Package,
    Project,
    Org,
    Notification,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Event {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub topic: Topic,
    pub org_id: Option<ObjectId>,
    pub project_id: Option<ObjectId>,
    pub user_id: Option<ObjectId>,
    pub number: Option<i64>,
}

fn note(topic: &str, about: Document) -> Op {
    let mut event = doc! { "_id": ObjectId::new(), "at": DateTime::now(), "topic": topic };
    event.extend(about);
    Op::Insert(EVENTS, event)
}

pub fn item_changed(project_id: ObjectId, number: i64) -> Op {
    note("item", doc! { "project_id": project_id, "number": number })
}

/// Many items of a project at once.
pub fn items_changed(project_id: ObjectId) -> Op {
    note("item", doc! { "project_id": project_id })
}

pub fn comments_changed(project_id: ObjectId, number: i64) -> Op {
    note(
        "comment",
        doc! { "project_id": project_id, "number": number },
    )
}

pub fn sprints_changed(project_id: ObjectId) -> Op {
    note("sprint", doc! { "project_id": project_id })
}

pub fn queries_changed(project_id: ObjectId) -> Op {
    note("query", doc! { "project_id": project_id })
}

pub fn dashboards_changed(project_id: ObjectId) -> Op {
    note("dashboard", doc! { "project_id": project_id })
}

pub fn code_changed(project_id: ObjectId) -> Op {
    note("code", doc! { "project_id": project_id })
}

pub fn run_changed(project_id: ObjectId, number: i64) -> Op {
    note("run", doc! { "project_id": project_id, "number": number })
}

/// Settings of pipelines.
pub fn runs_changed(project_id: ObjectId) -> Op {
    note("run", doc! { "project_id": project_id })
}

pub fn pages_changed(project_id: ObjectId) -> Op {
    note("page", doc! { "project_id": project_id })
}

pub fn tests_changed(project_id: ObjectId) -> Op {
    note("test", doc! { "project_id": project_id })
}

pub fn packages_changed(project_id: ObjectId) -> Op {
    note("package", doc! { "project_id": project_id })
}

pub fn project_changed(org_id: ObjectId, project_id: ObjectId) -> Op {
    note(
        "project",
        doc! { "org_id": org_id, "project_id": project_id },
    )
}

pub fn org_changed(org_id: ObjectId) -> Op {
    note("org", doc! { "org_id": org_id })
}

pub fn notified(user_id: ObjectId) -> Op {
    note("notification", doc! { "user_id": user_id })
}

#[derive(Clone, Debug)]
pub enum Signal {
    Event(Event),
    /// Some notes were missed, so everything on screen may be out of date.
    Resync,
}

/// Passes notes from the database to every connection of this server.
pub struct Hub {
    signals: broadcast::Sender<Signal>,
    started: OnceCell<()>,
    closing: watch::Sender<bool>,
}

impl Default for Hub {
    fn default() -> Self {
        Self {
            signals: broadcast::channel(BACKLOG).0,
            started: OnceCell::new(),
            closing: watch::channel(false).0,
        }
    }
}

impl Hub {
    /// Starts listening to the database with the first connection.
    pub async fn subscribe(&self, db: &Db) -> ApiResult<broadcast::Receiver<Signal>> {
        let receiver = self.signals.subscribe();
        self.started
            .get_or_try_init(|| async {
                let events = db.watch_events().await?;
                tokio::spawn(relay(db.clone(), events, self.signals.clone()));
                Ok::<_, mongodb::error::Error>(())
            })
            .await?;
        Ok(receiver)
    }

    /// Turns true when the server is stopping.
    pub fn closing(&self) -> watch::Receiver<bool> {
        self.closing.subscribe()
    }

    /// Ends every connection. They would otherwise keep a stopping server waiting forever.
    pub fn close(&self) {
        self.closing.send_replace(true);
    }
}

async fn relay(db: Db, mut events: EventStream, signals: broadcast::Sender<Signal>) {
    loop {
        match events.next().await {
            Some(Ok(change)) => {
                if let Some(event) = change.full_document {
                    // An error only means that nobody is connected right now.
                    let _ = signals.send(Signal::Event(event));
                }
                continue;
            }
            Some(Err(error)) => tracing::warn!(%error, "live updates were interrupted"),
            None => tracing::warn!("live updates ended; reconnecting"),
        }
        events = loop {
            tokio::time::sleep(RETRY).await;
            if let Ok(events) = db.watch_events().await {
                break events;
            }
        };
        let _ = signals.send(Signal::Resync);
    }
}
