//! What runners talk to: they ask for a job, report how it goes, and hand in the results.

use std::{collections::BTreeMap, time::Duration};

use axum::{
    Json,
    body::Body as RawBody,
    extract::{FromRequestParts, State},
    http::{HeaderMap, StatusCode, header::AUTHORIZATION, request::Parts},
    response::{IntoResponse, Response},
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{Bson, DateTime, Document, doc, oid::ObjectId, to_bson, to_document},
    options::ReturnDocument,
};
use serde::{Deserialize, Serialize};

use super::{Body, Path, Query, object_id};
use crate::{
    AppState,
    auth::{digest, new_token},
    db::{KEPT, Op},
    error::{ApiError, ApiResult, bad},
    hosted, live,
    models::{Kept, KeptFor, Progress, RunJob, Runner},
    pipeline::{Step, is_name},
    runs::{self, advance},
    store,
};

pub const RUNNER_PREFIX: &str = "slipway_runner_";
pub const JOB_PREFIX: &str = "slipway_job_";
/// How long a runner that finds nothing to do is kept waiting for work.
const PATIENCE: Duration = Duration::from_secs(20);
const MAX_LOG: i64 = 10 * 1024 * 1024;
const MAX_ARTIFACT: i64 = 1024 * 1024 * 1024;
const ARTIFACT_DAYS: i64 = 30;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// A runner, known by its token.
pub struct Known(Runner);

impl FromRequestParts<AppState> for Known {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        const WRONG: ApiError = ApiError::Unauthorized("That runner token is not valid.");
        let header = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        let token = header
            .and_then(|h| h.strip_prefix("Bearer "))
            .ok_or(WRONG)?;
        if !token.starts_with(RUNNER_PREFIX) {
            return Err(WRONG);
        }
        let runner = state
            .db
            .runners()
            .find_one(doc! { "token": digest(token) })
            .await?;
        Ok(Self(runner.ok_or(WRONG)?))
    }
}

#[derive(Deserialize)]
pub struct Offer {
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    version: String,
}

/// Everything a runner needs to know to do a job.
#[derive(Serialize)]
pub struct Assignment {
    id: String,
    title: String,
    image: String,
    steps: Vec<Step>,
    variables: BTreeMap<String, String>,
    secrets: BTreeMap<String, String>,
    artifacts: Vec<String>,
    /// Artifacts of the jobs this one needs, to unpack before it starts.
    inputs: Vec<Input>,
    timeout_minutes: i64,
    /// Where to clone the repository from, on this server.
    repo: String,
    sha: String,
    /// Password for cloning. It works for this repository, and only while the job runs.
    token: String,
}

#[derive(Serialize)]
struct Input {
    id: String,
    name: String,
}

pub async fn claim(
    State(state): State<AppState>,
    Known(runner): Known,
    Body(offer): Body<Offer>,
) -> ApiResult<Response> {
    let labels: Vec<&String> = offer
        .labels
        .iter()
        .filter(|label| is_name(label))
        .take(20)
        .collect();
    let version: String = offer.version.chars().take(40).collect();
    let mut closing = state.hub.closing();
    let deadline = tokio::time::Instant::now() + PATIENCE;
    loop {
        let seen = doc! { "seen_at": DateTime::now(), "labels": &labels, "version": &version };
        state
            .db
            .runners()
            .update_one(doc! { "_id": runner.id }, doc! { "$set": seen })
            .await?;
        if let Some(assignment) = take(&state, &runner, &labels).await? {
            return Ok(Json(assignment).into_response());
        }
        if tokio::time::Instant::now() >= deadline || *closing.borrow_and_update() {
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        // Looks again as soon as a job is queued on this server, and every few seconds for
        // the sake of those queued through another one.
        tokio::select! {
            () = state.work.notified() => {}
            () = tokio::time::sleep(Duration::from_secs(3)) => {}
            _ = closing.changed() => {}
        }
    }
}

async fn take(
    state: &AppState,
    runner: &Runner,
    labels: &[&String],
) -> ApiResult<Option<Assignment>> {
    let Some(org) = runner.org_id else {
        for (jobs, payer, minutes) in hosted::next(state, labels).await? {
            let taken = take_one(state, runner, jobs, Some((payer, minutes))).await?;
            if taken.is_some() {
                return Ok(taken);
            }
        }
        return Ok(None);
    };
    let mut suits = vec![Bson::Null];
    suits.extend(labels.iter().map(|label| Bson::from(label.as_str())));
    let jobs = doc! { "org_id": org, "status": "queued", "runs_on": { "$in": suits } };
    take_one(state, runner, jobs, None).await
}

/// `counted` is for build machines of this server: on whom the time goes, and how many minutes
/// the job may take at most.
async fn take_one(
    state: &AppState,
    runner: &Runner,
    jobs: Document,
    counted: Option<(ObjectId, i64)>,
) -> ApiResult<Option<Assignment>> {
    let db = &state.db;
    let token = format!("{JOB_PREFIX}{}", new_token());
    let now = DateTime::now();
    let found = db
        .jobs()
        .find_one_and_update(
            jobs,
            doc! { "$set": {
                "status": "running",
                "runner_id": runner.id,
                "runner": &runner.name,
                "payer": counted.map(|(payer, _)| payer),
                "token": digest(&token),
                "started_at": now,
                "heard_at": now,
            } },
        )
        .sort(doc! { "queued_at": 1, "_id": 1 })
        .return_document(ReturnDocument::After)
        .await?;
    let Some(job) = found else { return Ok(None) };
    advance(state, job.run_id).await?;
    match assignment(state, &job, token).await {
        Ok(mut assignment) => {
            if let Some((_, minutes)) = counted {
                assignment.timeout_minutes = assignment.timeout_minutes.min(minutes);
            }
            Ok(Some(assignment))
        }
        Err(ApiError::BadRequest(reason)) => {
            finish_job(state, &job, Progress::Failed, Some(reason)).await?;
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// Where a secret belongs, so that it cannot be passed off as another.
pub fn place(project: ObjectId, environment: Option<&str>, name: &str) -> String {
    format!("{project}/{}/{name}", environment.unwrap_or_default())
}

async fn assignment(state: &AppState, job: &RunJob, token: String) -> ApiResult<Assignment> {
    let db = &state.db;
    let gone = || bad("The project or repository is gone.");
    let run = db
        .runs()
        .find_one(doc! { "_id": job.run_id })
        .await?
        .ok_or_else(gone)?;
    let project = db
        .projects()
        .find_one(doc! { "_id": job.project_id })
        .await?
        .ok_or_else(gone)?;
    let org = db
        .orgs()
        .find_one(doc! { "_id": job.org_id })
        .await?
        .ok_or_else(gone)?;

    let mut secrets = BTreeMap::new();
    for name in &job.spec.secrets {
        // One kept for the environment goes before one for the whole project.
        let mut value = None;
        for environment in [job.environment.as_deref(), None] {
            let filter =
                doc! { "project_id": project.id, "environment": environment, "name": name };
            if let Some(secret) = db.secrets().find_one(filter).await? {
                let place = place(project.id, environment, name);
                value = Some(state.vault.unlock(&secret.value.bytes, &place)?);
                break;
            }
        }
        let value = value.ok_or_else(|| bad(format!("There is no secret {name}.")))?;
        secrets.insert(name.clone(), value);
    }

    let filter = doc! { "run_id": run.id, "job": { "$in": &job.needs } };
    let inputs: Vec<Kept> = db
        .kept_files()
        .find(filter)
        .sort(doc! { "_id": 1 })
        .await?
        .try_collect()
        .await?;
    let path = format!("{}/{}/{}", org.slug, project.key, run.repo);
    let mut variables: BTreeMap<String, String> = [
        ("CI", "true".to_owned()),
        ("SLIPWAY_PROJECT", format!("{}/{}", org.slug, project.key)),
        ("SLIPWAY_REPO", run.repo.clone()),
        ("SLIPWAY_RUN", run.number.to_string()),
        ("SLIPWAY_JOB", job.key.clone()),
        ("SLIPWAY_BRANCH", run.branch.clone()),
        ("SLIPWAY_SHA", run.sha.clone()),
        (
            "SLIPWAY_PULL",
            run.pull.map(|n| n.to_string()).unwrap_or_default(),
        ),
        (
            "SLIPWAY_ENVIRONMENT",
            job.environment.clone().unwrap_or_default(),
        ),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect();
    variables.extend(job.spec.variables.clone());
    Ok(Assignment {
        id: job.id.to_hex(),
        title: format!("{path} #{} {}", run.number, job.key),
        image: job.spec.image.clone(),
        steps: job.spec.steps.clone(),
        variables,
        secrets,
        artifacts: job.spec.artifacts.clone(),
        inputs: inputs
            .into_iter()
            .map(|k| Input {
                id: k.id.to_hex(),
                name: k.name,
            })
            .collect(),
        timeout_minutes: job.spec.timeout_minutes,
        repo: format!("/git/{path}.git"),
        sha: run.sha,
        token,
    })
}

/// The job, provided this runner is still supposed to be doing it. A runner that gets a
/// conflict stops working on it.
async fn own_job(state: &AppState, runner: &Runner, id: &str) -> ApiResult<RunJob> {
    let filter = doc! {
        "_id": object_id(id, "Job")?, "runner_id": runner.id, "status": "running",
    };
    let job = state.db.jobs().find_one(filter).await?;
    job.ok_or(ApiError::Conflict(
        "This job is no longer yours. Stop working on it.".into(),
    ))
}

#[derive(Deserialize)]
pub struct Report {
    step: Option<usize>,
    status: Option<Progress>,
    #[serde(default)]
    text: String,
}

/// Says that the runner is still there, and what has happened since the last time.
pub async fn report(
    State(state): State<AppState>,
    Known(runner): Known,
    Path(id): Path<String>,
    Body(report): Body<Report>,
) -> ApiResult<StatusCode> {
    let db = &state.db;
    let job = own_job(&state, &runner, &id).await?;
    let now = DateTime::now();
    let mut set = doc! { "heard_at": now };
    let step = report.step.unwrap_or(0);
    if report.step.is_some() && step >= job.steps.len() {
        return Err(bad("There is no such step."));
    }
    if let (Some(step), Some(status)) = (report.step, report.status) {
        set.insert(format!("steps.{step}.status"), to_bson(&status)?);
        let field = if status.is_finished() {
            "finished_at"
        } else {
            "started_at"
        };
        set.insert(format!("steps.{step}.{field}"), now);
    }
    let size = report.text.len() as i64;
    let room = job.log_bytes < MAX_LOG;
    if size > 0 && room {
        let full = job.log_bytes + size >= MAX_LOG;
        let text = if full {
            "\n(The log is too long. The rest is left out.)\n"
        } else {
            &report.text
        };
        db.logs()
            .insert_one(doc! {
                "_id": ObjectId::new(), "job_id": job.id, "project_id": job.project_id,
                "step": step as i64, "text": text, "at": now,
            })
            .await?;
    }
    let update = doc! { "$set": set, "$inc": { "log_bytes": size } };
    // As it was before, so that the time between two reports is counted once.
    let before = db
        .jobs()
        .find_one_and_update(doc! { "_id": job.id, "status": "running" }, update)
        .await?;
    if let Some(before) = before
        && !hosted::count(&state, &before, now).await?
    {
        let reason = "This month's build minutes are used up.".to_owned();
        finish_job(&state, &job, Progress::Failed, Some(reason)).await?;
        return Ok(StatusCode::NO_CONTENT);
    }
    if report.status.is_some() {
        db.write_all(&[live::run_changed(job.project_id, job.run)])
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Outcome {
    passed: bool,
    error: Option<String>,
}

pub async fn finish(
    State(state): State<AppState>,
    Known(runner): Known,
    Path(id): Path<String>,
    Body(outcome): Body<Outcome>,
) -> ApiResult<StatusCode> {
    let job = own_job(&state, &runner, &id).await?;
    let status = if outcome.passed {
        Progress::Passed
    } else {
        Progress::Failed
    };
    let error = outcome.error.map(|error| error.chars().take(500).collect());
    finish_job(&state, &job, status, error).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn finish_job(
    state: &AppState,
    job: &RunJob,
    status: Progress,
    error: Option<String>,
) -> ApiResult<()> {
    let now = DateTime::now();
    let set = doc! {
        "status": to_bson(&status)?,
        "error": error,
        "finished_at": now,
        "heard_at": now,
        "token": Bson::Null,
    };
    let running = doc! { "_id": job.id, "status": "running" };
    let before = state
        .db
        .jobs()
        .find_one_and_update(running, doc! { "$set": set })
        .await?;
    if let Some(before) = before {
        hosted::count(state, &before, now).await?;
    }
    // Steps that were never reached did not fail; they were not tried.
    let unreached = doc! { "$set": { "steps.$[step].status": "skipped" } };
    state
        .db
        .jobs()
        .update_one(doc! { "_id": job.id }, unreached)
        .array_filters([doc! { "step.status": { "$in": ["waiting", "running"] } }])
        .await?;
    runs::advance(state, job.run_id).await?;
    state.work.notify_waiters();
    Ok(())
}

#[derive(Deserialize)]
pub struct Named {
    name: String,
}

/// The body is the packed artifact.
pub async fn keep(
    State(state): State<AppState>,
    Known(runner): Known,
    Path(id): Path<String>,
    Query(params): Query<Named>,
    headers: HeaderMap,
    body: RawBody,
) -> ApiResult<StatusCode> {
    let db = &state.db;
    let job = own_job(&state, &runner, &id).await?;
    let clean = |c: char| {
        if c.is_ascii_alphanumeric() || "-_.".contains(c) {
            c
        } else {
            '-'
        }
    };
    let name: String = params
        .name
        .trim_matches('/')
        .chars()
        .map(clean)
        .take(100)
        .collect();
    let name = format!("{}.tar.gz", name.trim_start_matches('.'));
    let stored = store::receive(db, job.org_id, &name, MAX_ARTIFACT, &headers, body).await?;
    let now = DateTime::now();
    let kept = Kept {
        id: stored.id,
        org_id: job.org_id,
        project_id: job.project_id,
        kept_for: KeptFor::Artifact,
        run_id: Some(job.run_id),
        job: Some(job.key),
        package: None,
        version: None,
        name,
        size: stored.size,
        sha256: stored.sha256.clone(),
        added_by: runner.name,
        created_at: now,
        expires_at: Some(DateTime::from_millis(
            now.timestamp_millis() + ARTIFACT_DAYS * DAY_MS,
        )),
    };
    let ops = [
        stored.room(),
        Op::Insert(KEPT, to_document(&kept)?),
        live::run_changed(job.project_id, job.run),
    ];
    if let Err(error) = db.write_all(&ops).await {
        db.delete_files(&[stored.id]).await;
        return Err(error);
    }
    Ok(StatusCode::CREATED)
}

/// Hands out an artifact of a job that this one needs.
pub async fn input(
    State(state): State<AppState>,
    Known(runner): Known,
    Path((id, file)): Path<(String, String)>,
) -> ApiResult<Response> {
    let job = own_job(&state, &runner, &id).await?;
    let filter = doc! {
        "_id": object_id(&file, "File")?, "run_id": job.run_id, "job": { "$in": &job.needs },
    };
    let kept = state.db.kept_files().find_one(filter).await?;
    let kept = kept.ok_or(ApiError::NotFound("File not found."))?;
    store::send(
        &state.db,
        kept.id,
        &kept.name,
        "application/gzip",
        kept.size,
    )
    .await
}
