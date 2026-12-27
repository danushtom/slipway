//! Build machines of whoever runs this server, for organisations that have none of their own.
//!
//! They are runners that belong to no organisation (`Runner::org_id` is empty) and are added
//! with a command on the server, never through the web. Before one of them takes a job, this
//! decides whether the organisation may use it: there is a number of minutes a month, and of
//! jobs at the same time, in every plan. Time is counted while a job runs, each time its runner
//! reports, so that neither deleting a project nor stopping a server makes it free.
//!
//! What keeps jobs apart from each other and from the machine is up to the runner; see its
//! `sandbox` mode and docs/PIPELINES.md.

use std::collections::BTreeSet;

use futures_util::TryStreamExt;
use mongodb::{
    bson::{Bson, DateTime, Document, doc, oid::ObjectId},
    options::ReturnDocument,
};
use serde::{Deserialize, Serialize};

use crate::{
    AppState,
    db::Db,
    error::ApiResult,
    models::{Org, OrgRole, RunJob, Runner},
    plans::Plan,
    routes::iso,
};

/// Nobody's job may keep a shared machine longer than this.
pub const LONGEST_JOB: i64 = 60;
/// A runner asks for work at least every 20 seconds.
const ONLINE_MS: i64 = 60_000;
const MINUTE_MS: i64 = 60_000;
/// How often a running job is checked against the minutes that are left.
const CHECK_MS: i64 = 30_000;

/// What somebody has used in a month.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BuildTime {
    /// An organisation, or on the free plan its owner. See [`payer`].
    pub payer: ObjectId,
    /// Such as "2026-12", in UTC.
    pub month: String,
    pub ms: i64,
}

/// How an organisation stands with the shared machines.
#[derive(Clone, Debug, Serialize)]
pub struct Standing {
    /// Whether it wants to use them.
    pub enabled: bool,
    pub used_minutes: i64,
}

fn month() -> String {
    iso(DateTime::now()).chars().take(7).collect()
}

/// On whom time is counted. Free organisations of one owner share their minutes: otherwise
/// everyone who makes ten of them has ten times as many.
fn payer(org: &Org) -> ObjectId {
    let owner = org.members.iter().find(|m| m.role == OrgRole::Owner);
    match (org.plan, owner) {
        (Plan::Free, Some(owner)) => owner.user_id,
        _ => org.id,
    }
}

async fn used_ms(db: &Db, payer: ObjectId) -> ApiResult<i64> {
    let filter = doc! { "payer": payer, "month": month() };
    Ok(db.build_time().find_one(filter).await?.map_or(0, |t| t.ms))
}

/// Whether there are shared machines at all.
pub async fn exist(db: &Db) -> ApiResult<bool> {
    let shared = doc! { "org_id": Bson::Null };
    Ok(db.runners().find_one(shared).await?.is_some())
}

/// Nothing on a server without shared machines.
pub async fn standing(db: &Db, org: &Org) -> ApiResult<Option<Standing>> {
    if !exist(db).await? {
        return Ok(None);
    }
    Ok(Some(Standing {
        enabled: !org.own_machines_only,
        // A minute that has begun is shown, but only real time is counted.
        used_minutes: (used_ms(db, payer(org)).await? + MINUTE_MS - 1) / MINUTE_MS,
    }))
}

/// Why an organisation may not use a shared machine now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum No {
    Unwanted,
    Unconfirmed,
    UsedUp,
    Busy,
}

/// The minutes that are left, or why there are none.
async fn room(state: &AppState, org: &Org) -> ApiResult<Result<i64, No>> {
    let db = &state.db;
    if org.own_machines_only {
        return Ok(Err(No::Unwanted));
    }
    let limits = org.plan.limits();
    let payer = payer(org);
    if org.plan == Plan::Free && state.mail.is_on() {
        // A made-up address costs nothing, and computing time is worth money to some.
        let owner = db.users().find_one(doc! { "_id": payer }).await?;
        if !owner.is_some_and(|owner| owner.verified) {
            return Ok(Err(No::Unconfirmed));
        }
    }
    let left = limits.build_minutes * MINUTE_MS - used_ms(db, payer).await?;
    if left < MINUTE_MS {
        return Ok(Err(No::UsedUp));
    }
    let running = doc! { "status": "running", "payer": payer };
    if db.jobs().count_documents(running).await? as i64 >= limits.builds_at_once {
        return Ok(Err(No::Busy));
    }
    Ok(Ok(left / MINUTE_MS))
}

/// Whether a runner of this organisation, or a shared one, has been heard of lately.
async fn online(db: &Db, org_id: Bson) -> ApiResult<bool> {
    let since = DateTime::from_millis(DateTime::now().timestamp_millis() - ONLINE_MS);
    let filter = doc! { "org_id": org_id, "seen_at": { "$gte": since } };
    Ok(db.runners().find_one(filter).await?.is_some())
}

/// The labels of its own runners that are there, or nothing if none is.
async fn own_labels(db: &Db, org_id: ObjectId) -> ApiResult<Option<BTreeSet<String>>> {
    let since = DateTime::from_millis(DateTime::now().timestamp_millis() - ONLINE_MS);
    let filter = doc! { "org_id": org_id, "seen_at": { "$gte": since } };
    let online: Vec<Runner> = db.runners().find(filter).await?.try_collect().await?;
    if online.is_empty() {
        return Ok(None);
    }
    Ok(Some(online.into_iter().flat_map(|r| r.labels).collect()))
}

/// Which waiting jobs a shared machine may take, and how long they may run. Organisations come
/// in the order of whose job has waited longest, and one that has as many running as its plan
/// allows is passed over, so that nobody can keep the others waiting.
pub async fn next(
    state: &AppState,
    labels: &[&String],
) -> ApiResult<Vec<(Document, ObjectId, i64)>> {
    let db = &state.db;
    let mut suits = vec![Bson::Null];
    suits.extend(labels.iter().map(|label| Bson::from(label.as_str())));
    let waiting = [
        doc! { "$match": { "status": "queued", "runs_on": { "$in": &suits } } },
        doc! { "$group": { "_id": "$org_id", "since": { "$min": "$queued_at" } } },
        doc! { "$sort": { "since": 1 } },
        doc! { "$limit": 100 },
    ];
    let waiting: Vec<Document> = db.jobs().aggregate(waiting).await?.try_collect().await?;
    let mut may = Vec::new();
    for group in waiting {
        let Ok(id) = group.get_object_id("_id") else {
            continue;
        };
        let Some(org) = db.orgs().find_one(doc! { "_id": id }).await? else {
            continue;
        };
        // Its own runner does what it can, even if the job has to wait for it a little.
        let mut left = suits.clone();
        if let Some(own) = own_labels(db, org.id).await? {
            left.retain(|suit| suit.as_str().is_some_and(|label| !own.contains(label)));
        }
        if left.is_empty() {
            continue;
        }
        if let Ok(minutes) = room(state, &org).await? {
            let jobs = doc! { "org_id": org.id, "status": "queued", "runs_on": { "$in": left } };
            may.push((jobs, payer(&org), minutes.min(LONGEST_JOB)));
        }
    }
    Ok(may)
}

/// Counts the time since the runner of this job was last heard, as `before` has it. Returns
/// whether there are minutes left.
pub async fn count(state: &AppState, before: &RunJob, now: DateTime) -> ApiResult<bool> {
    let db = &state.db;
    let (Some(payer), Some(heard)) = (before.payer, before.heard_at) else {
        return Ok(true);
    };
    let ms = now.timestamp_millis() - heard.timestamp_millis();
    if ms <= 0 {
        return Ok(true);
    }
    let total = db
        .build_time()
        .find_one_and_update(
            doc! { "payer": payer, "month": month() },
            doc! { "$inc": { "ms": ms } },
        )
        .upsert(true)
        .return_document(ReturnDocument::After)
        .await?
        .map_or(ms, |t| t.ms);
    if total / CHECK_MS == (total - ms) / CHECK_MS {
        return Ok(true);
    }
    let Some(org) = db.orgs().find_one(doc! { "_id": before.org_id }).await? else {
        return Ok(false);
    };
    Ok(total < org.plan.limits().build_minutes * MINUTE_MS)
}

/// What to tell people whose job is waiting, if they can do something about it.
pub async fn why_waiting(state: &AppState, job: &RunJob) -> ApiResult<Option<String>> {
    let db = &state.db;
    if !exist(db).await? {
        return Ok(None);
    }
    let Some(org) = db.orgs().find_one(doc! { "_id": job.org_id }).await? else {
        return Ok(None);
    };
    if let Some(own) = own_labels(db, org.id).await?
        && job.runs_on.as_ref().is_none_or(|l| own.contains(l))
    {
        return Ok(Some("One of your own runners takes it next.".into()));
    }
    let reason = match room(state, &org).await? {
        Err(No::Unwanted) => {
            "Your organisation only uses its own runners, and none that suits is connected.".into()
        }
        Err(No::Unconfirmed) => {
            "The owner of this organisation has to confirm their email address first.".into()
        }
        Err(No::UsedUp) => format!(
            "All {} build minutes of this month are used. They start again next month, and a \
             runner of your own has no limit.",
            org.plan.limits().build_minutes
        ),
        Err(No::Busy) => format!(
            "Your plan runs {} at a time. This one is next.",
            match org.plan.limits().builds_at_once {
                1 => "one job".into(),
                n => format!("{n} jobs"),
            }
        ),
        Ok(_) if job.runs_on.is_some() => format!(
            "It asks for a runner with the label {}.",
            job.runs_on.as_deref().unwrap_or_default()
        ),
        Ok(_) if !online(db, Bson::Null).await? => {
            "None of our build machines can be reached right now. It starts as soon as one can."
                .into()
        }
        Ok(_) => "One of our build machines takes it in a moment.".into(),
    };
    Ok(Some(reason))
}
