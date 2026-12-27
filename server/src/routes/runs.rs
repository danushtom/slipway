//! Looking at pipeline runs, and starting and stopping them.

use axum::{Json, extract::State, http::StatusCode, response::Response};
use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc, oid::ObjectId};
use serde::{Deserialize, Serialize};

use super::{Body, Page, Path, Query, cut_page, iso, object_id};
use crate::{
    AppState,
    auth::{CurrentUser, project_access, project_for},
    error::{ApiError, ApiResult, bad},
    hosted,
    models::{Kept, Progress, Project, Role, Run, RunJob, StepState, Trigger, User},
    runs::{advance, by_hand, cancel, jobs_of},
    store,
};

const MISSING: ApiError = ApiError::NotFound("Run not found.");

#[derive(Serialize)]
pub struct RunView {
    number: i64,
    name: String,
    title: String,
    repo: String,
    branch: String,
    sha: String,
    trigger: Trigger,
    pull: Option<i64>,
    status: Progress,
    error: Option<String>,
    started_by_name: String,
    created_at: String,
    finished_at: Option<String>,
}

impl From<Run> for RunView {
    fn from(r: Run) -> Self {
        Self {
            number: r.number,
            name: r.name,
            title: r.title,
            repo: r.repo,
            branch: r.branch,
            sha: r.sha,
            trigger: r.trigger,
            pull: r.pull,
            status: r.status,
            error: r.error,
            started_by_name: r.started_by_name,
            created_at: iso(r.created_at),
            finished_at: r.finished_at.map(iso),
        }
    }
}

#[derive(Serialize)]
pub struct StepView {
    name: String,
    status: Progress,
    started_at: Option<String>,
    finished_at: Option<String>,
}

impl From<StepState> for StepView {
    fn from(s: StepState) -> Self {
        Self {
            name: s.name,
            status: s.status,
            started_at: s.started_at.map(iso),
            finished_at: s.finished_at.map(iso),
        }
    }
}

#[derive(Serialize)]
pub struct JobView {
    key: String,
    needs: Vec<String>,
    status: Progress,
    error: Option<String>,
    environment: Option<String>,
    approved_by: Option<String>,
    /// Whether the person asking may approve it.
    can_approve: bool,
    runner: Option<String>,
    /// Why it is waiting for a runner, where the reason is known.
    waits_for: Option<String>,
    steps: Vec<StepView>,
    started_at: Option<String>,
    finished_at: Option<String>,
}

#[derive(Serialize)]
pub struct ArtifactView {
    id: String,
    name: String,
    job: String,
    size: i64,
    expires_at: Option<String>,
}

#[derive(Serialize)]
pub struct RunDetail {
    #[serde(flatten)]
    run: RunView,
    jobs: Vec<JobView>,
    artifacts: Vec<ArtifactView>,
}

#[derive(Deserialize)]
pub struct Filters {
    repo: Option<String>,
    branch: Option<String>,
    sha: Option<String>,
    status: Option<Progress>,
    after: Option<i64>,
}

type RunAddress = Path<(String, String, i64)>;

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Query(filters): Query<Filters>,
) -> ApiResult<Json<Page<RunView>>> {
    const LIMIT: usize = 30;
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let mut filter = doc! { "project_id": project.id };
    for (name, value) in [
        ("repo", filters.repo),
        ("branch", filters.branch),
        ("sha", filters.sha),
    ] {
        if let Some(value) = value {
            filter.insert(name, value);
        }
    }
    if let Some(status) = filters.status {
        filter.insert("status", mongodb::bson::to_bson(&status)?);
    }
    if let Some(after) = filters.after {
        filter.insert("number", doc! { "$lt": after });
    }
    let mut rows: Vec<Run> = state
        .db
        .runs()
        .find(filter)
        .sort(doc! { "number": -1 })
        .limit(LIMIT as i64 + 1)
        .await?
        .try_collect()
        .await?;
    let next = cut_page(&mut rows, LIMIT, |run| run.number.to_string());
    Ok(Json(Page {
        items: rows.into_iter().map(Into::into).collect(),
        next,
    }))
}

async fn find(state: &AppState, project: &Project, number: i64) -> ApiResult<Run> {
    let filter = doc! { "project_id": project.id, "number": number };
    state.db.runs().find_one(filter).await?.ok_or(MISSING)
}

/// Whether someone may let a job go to its environment.
async fn may_approve(
    state: &AppState,
    project: &Project,
    job: &RunJob,
    user: &User,
) -> ApiResult<bool> {
    let filter = doc! { "project_id": project.id, "name": &job.environment };
    let environment = state.db.environments().find_one(filter).await?;
    Ok(environment.is_some_and(|e| e.approvers.contains(&user.id)))
}

async fn detail(
    state: &AppState,
    project: &Project,
    run: Run,
    user: &User,
) -> ApiResult<Json<RunDetail>> {
    let mut jobs = Vec::new();
    for job in jobs_of(&state.db, run.id).await? {
        let waits = job.status == Progress::Approval;
        let waits_for = match job.status {
            Progress::Queued => hosted::why_waiting(state, &job).await?,
            _ => None,
        };
        jobs.push(JobView {
            waits_for,
            can_approve: waits && may_approve(state, project, &job, user).await?,
            key: job.key,
            needs: job.needs,
            status: job.status,
            error: job.error,
            environment: job.environment,
            approved_by: job.approved_by,
            runner: job.runner,
            steps: job.steps.into_iter().map(Into::into).collect(),
            started_at: job.started_at.map(iso),
            finished_at: job.finished_at.map(iso),
        });
    }
    let kept: Vec<Kept> = state
        .db
        .kept_files()
        .find(doc! { "run_id": run.id })
        .sort(doc! { "_id": 1 })
        .await?
        .try_collect()
        .await?;
    let artifact = |kept: Kept| ArtifactView {
        id: kept.id.to_hex(),
        name: kept.name,
        job: kept.job.unwrap_or_default(),
        size: kept.size,
        expires_at: kept.expires_at.map(iso),
    };
    let artifacts = kept.into_iter().map(artifact).collect();
    Ok(Json(RunDetail {
        run: run.into(),
        jobs,
        artifacts,
    }))
}

pub async fn show(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): RunAddress,
) -> ApiResult<Json<RunDetail>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let run = find(&state, &project, number).await?;
    detail(&state, &project, run, &user).await
}

#[derive(Deserialize)]
pub struct NewRun {
    repo: String,
    /// Branch to run for. The default branch if left out.
    branch: Option<String>,
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<NewRun>,
) -> ApiResult<(StatusCode, Json<RunView>)> {
    let project = project_for(&state.db, &user, &org, &key, Role::Member).await?;
    let filter = doc! { "project_id": project.id, "name": &input.repo };
    let repo = state.db.repos().find_one(filter).await?;
    let repo = repo.ok_or(ApiError::NotFound("Repository not found."))?;
    let branch = input.branch.unwrap_or_else(|| repo.default_branch.clone());
    let sha = state.git.branch(repo.id, &branch).await?;
    let sha = sha.ok_or(ApiError::NotFound("There is no such branch."))?;
    let run = by_hand(&state, &project, &repo, &user, &branch, &sha).await?;
    state.work.notify_waiters();
    Ok((StatusCode::CREATED, Json(run.into())))
}

/// Does the same again, with the same commit.
pub async fn again(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): RunAddress,
) -> ApiResult<(StatusCode, Json<RunView>)> {
    let project = project_for(&state.db, &user, &org, &key, Role::Member).await?;
    let old = find(&state, &project, number).await?;
    let repo = state
        .db
        .repos()
        .find_one(doc! { "_id": old.repo_id })
        .await?;
    let repo = repo.ok_or(ApiError::NotFound("Repository not found."))?;
    let run = by_hand(&state, &project, &repo, &user, &old.branch, &old.sha).await?;
    state.work.notify_waiters();
    Ok((StatusCode::CREATED, Json(run.into())))
}

pub async fn stop(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): RunAddress,
) -> ApiResult<Json<RunDetail>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Member).await?;
    let run = find(&state, &project, number).await?;
    cancel(&state, &run).await?;
    let run = find(&state, &project, number).await?;
    detail(&state, &project, run, &user).await
}

#[derive(Deserialize)]
pub struct Decision {
    approve: bool,
}

pub async fn decide(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number, job)): Path<(String, String, i64, String)>,
    Body(decision): Body<Decision>,
) -> ApiResult<Json<RunDetail>> {
    let access = project_access(&state.db, &user, &org, &key, Role::Member).await?;
    let project = access.project;
    let run = find(&state, &project, number).await?;
    let filter = doc! { "run_id": run.id, "key": job };
    let job = state.db.jobs().find_one(filter).await?;
    let job = job.ok_or(ApiError::NotFound("Job not found."))?;
    if !may_approve(&state, &project, &job, &user).await? {
        return Err(ApiError::Forbidden(
            "Only those named for this environment can decide.",
        ));
    }
    let mut set = doc! { "approved_by": &user.name, "queued_at": DateTime::now() };
    if decision.approve {
        set.insert("status", "queued");
    } else {
        set.insert("status", "canceled");
        set.insert("error", format!("{} said no.", user.name));
        set.insert("finished_at", DateTime::now());
    }
    let waiting = doc! { "_id": job.id, "status": "approval" };
    let done = state
        .db
        .jobs()
        .update_one(waiting, doc! { "$set": set })
        .await?;
    if done.matched_count == 0 {
        return Err(bad("This job is not waiting for approval."));
    }
    advance(&state, run.id).await?;
    state.work.notify_waiters();
    let run = find(&state, &project, number).await?;
    detail(&state, &project, run, &user).await
}

#[derive(Deserialize)]
pub struct LogParams {
    after: Option<String>,
}

#[derive(Serialize)]
pub struct LogPart {
    id: String,
    step: i64,
    text: String,
}

/// What a job has written since `after`, oldest first.
pub async fn log(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number, job)): Path<(String, String, i64, String)>,
    Query(params): Query<LogParams>,
) -> ApiResult<Json<Page<LogPart>>> {
    const LIMIT: usize = 200;
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let run = find(&state, &project, number).await?;
    let job = state
        .db
        .jobs()
        .find_one(doc! { "run_id": run.id, "key": job })
        .await?;
    let job = job.ok_or(ApiError::NotFound("Job not found."))?;
    let mut filter = doc! { "job_id": job.id };
    if let Some(after) = params.after {
        filter.insert("_id", doc! { "$gt": object_id(&after, "Page")? });
    }
    let limit = LIMIT as i64 + 1;
    let rows = state
        .db
        .logs()
        .find(filter)
        .sort(doc! { "_id": 1 })
        .limit(limit)
        .await?;
    let mut rows: Vec<Document> = rows.try_collect().await?;
    let id = |row: &Document| {
        row.get_object_id("_id")
            .map(ObjectId::to_hex)
            .unwrap_or_default()
    };
    let next = cut_page(&mut rows, LIMIT, id);
    let part = |row: &Document| LogPart {
        id: id(row),
        step: row.get_i64("step").unwrap_or(0),
        text: row.get_str("text").unwrap_or_default().to_owned(),
    };
    Ok(Json(Page {
        items: rows.iter().map(part).collect(),
        next,
    }))
}

pub async fn artifact(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number, id)): Path<(String, String, i64, String)>,
) -> ApiResult<Response> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let run = find(&state, &project, number).await?;
    let filter = doc! { "_id": object_id(&id, "File")?, "run_id": run.id };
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
