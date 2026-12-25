use std::{collections::HashMap, convert::Infallible, time::Duration};

use axum::{
    extract::State,
    http::HeaderMap,
    response::sse::{Event as Message, KeepAlive, Sse},
};
use futures_util::{Stream, TryStreamExt, stream};
use mongodb::bson::{DateTime, Document, doc, oid::ObjectId};
use serde_json::{Value, json};
use tokio::{
    sync::{broadcast, watch},
    time::{Interval, MissedTickBehavior, interval},
};

use crate::{
    AppState,
    auth::{CurrentUser, session_id},
    db::Db,
    error::ApiResult,
    live::{Event, Signal, Topic},
    models::{Org, OrgRole},
};

/// How often a connection checks that its session is still valid.
const CHECK: Duration = Duration::from_secs(30);

/// A stream of notes about everything the user can open, for as long as they stay signed in.
pub async fn stream(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    headers: HeaderMap,
) -> ApiResult<Sse<impl Stream<Item = Result<Message, Infallible>>>> {
    // Listening starts before access is loaded, so no change falls in between.
    let signals = state.hub.subscribe(&state.db).await?;
    let reach = Reach::load(&state.db, user.id).await?;
    let mut check = interval(CHECK);
    check.set_missed_tick_behavior(MissedTickBehavior::Delay);
    check.reset();
    let feed = Feed {
        closing: state.hub.closing(),
        db: state.db,
        session: session_id(&headers).unwrap_or_default(),
        signals,
        reach,
        check,
    };
    let messages = stream::unfold(feed, |mut feed| async move {
        let note = feed.next().await?;
        Some((Ok(Message::default().data(note.to_string())), feed))
    });
    Ok(Sse::new(messages).keep_alive(KeepAlive::default()))
}

struct Feed {
    db: Db,
    session: String,
    signals: broadcast::Receiver<Signal>,
    reach: Reach,
    check: Interval,
    closing: watch::Receiver<bool>,
}

impl Feed {
    /// The next note for this user. `None` ends the connection; the browser then reconnects,
    /// and is turned away if it is no longer signed in.
    async fn next(&mut self) -> Option<Value> {
        loop {
            let signal = tokio::select! {
                _ = self.closing.wait_for(|closing| *closing) => return None,
                _ = self.check.tick() => None,
                signal = self.signals.recv() => Some(signal),
            };
            match signal {
                None => {
                    let session = doc! {
                        "_id": &self.session, "expires_at": { "$gt": DateTime::now() },
                    };
                    self.db.sessions().find_one(session).await.ok()??;
                }
                Some(Ok(Signal::Event(event))) => {
                    if let Some(note) = self.translate(&event).await? {
                        return Some(note);
                    }
                }
                Some(Ok(Signal::Resync) | Err(broadcast::error::RecvError::Lagged(_))) => {
                    self.reach = Reach::load(&self.db, self.reach.user_id).await.ok()?;
                    return Some(json!({ "topic": "resync" }));
                }
                Some(Err(broadcast::error::RecvError::Closed)) => return None,
            }
        }
    }

    /// Turns an event into a note, or nothing when it does not concern this user. The outer
    /// `None` means their access could not be checked, which ends the connection.
    async fn translate(&mut self, event: &Event) -> Option<Option<Value>> {
        let mut project = event
            .project_id
            .and_then(|id| self.reach.projects.get(&id).cloned());
        let mut org = event
            .org_id
            .and_then(|id| self.reach.orgs.get(&id).cloned());
        if matches!(event.topic, Topic::Org | Topic::Project) {
            // Who can open what may have changed. Someone who just lost access still gets
            // this one note, so that their page finds out.
            self.reach = Reach::load(&self.db, self.reach.user_id).await.ok()?;
            project = project.or_else(|| {
                event
                    .project_id
                    .and_then(|id| self.reach.projects.get(&id).cloned())
            });
            org = org.or_else(|| {
                event
                    .org_id
                    .and_then(|id| self.reach.orgs.get(&id).cloned())
            });
        }
        let concerns = match event.topic {
            Topic::Notification => event.user_id == Some(self.reach.user_id),
            Topic::Org => org.is_some(),
            _ => project.is_some(),
        };
        Some(concerns.then(|| {
            json!({
                "topic": event.topic, "org": org, "project": project, "number": event.number,
            })
        }))
    }
}

/// The organisations and projects a user can open, by id, with their addresses.
pub struct Reach {
    user_id: ObjectId,
    orgs: HashMap<ObjectId, String>,
    pub projects: HashMap<ObjectId, String>,
}

impl Reach {
    pub async fn load(db: &Db, user_id: ObjectId) -> ApiResult<Self> {
        let orgs: Vec<Org> = db
            .orgs()
            .find(doc! { "members.user_id": user_id })
            .await?
            .try_collect()
            .await?;
        let (all, some): (Vec<&Org>, Vec<&Org>) = orgs
            .iter()
            .partition(|org| org.role_of(user_id) >= Some(OrgRole::Admin));
        let ids = |orgs: Vec<&Org>| orgs.iter().map(|org| org.id).collect::<Vec<_>>();
        let found: Vec<Document> = db
            .projects()
            .clone_with_type::<Document>()
            .find(doc! { "$or": [
                { "org_id": { "$in": ids(all) } },
                { "org_id": { "$in": ids(some) }, "members.user_id": user_id },
            ] })
            .projection(doc! { "org_id": 1, "key": 1 })
            .await?
            .try_collect()
            .await?;
        let orgs: HashMap<ObjectId, String> =
            orgs.into_iter().map(|org| (org.id, org.slug)).collect();
        let projects = found
            .iter()
            .filter_map(|project| {
                let slug = orgs.get(&project.get_object_id("org_id").ok()?)?;
                let path = format!("{slug}/{}", project.get_str("key").ok()?);
                Some((project.get_object_id("_id").ok()?, path))
            })
            .collect();
        Ok(Self {
            user_id,
            orgs,
            projects,
        })
    }
}
