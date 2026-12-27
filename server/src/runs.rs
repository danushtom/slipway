//! The life of a pipeline run: when one starts, which of its jobs may go, and how it ends.
//! Runners do the work; see `routes/runner.rs` for what they talk to.

use std::time::Duration;

use futures_util::TryStreamExt;
use mongodb::bson::{Bson, DateTime, doc, oid::ObjectId, to_bson, to_document};

use crate::{
    AppState,
    db::{Db, JOBS, KEPT, Op, RUNS},
    error::{ApiError, ApiResult},
    live,
    models::{
        Environment, Kept, Progress, Project, Pull, Reason, Repo, Run, RunJob, StepState, Trigger,
        User,
    },
    notify::{About, tell},
    pipeline::{self, Pipeline},
    routes::git_http::Update,
    store::give_back,
};

/// A runner that is silent for this long is taken to be gone.
const SILENCE: Duration = Duration::from_secs(120);
const SWEEP: Duration = Duration::from_secs(20);

const FINISHED: [&str; 4] = ["passed", "failed", "canceled", "skipped"];

/// What a new run is about.
pub struct Start<'a> {
    pub trigger: Trigger,
    pub branch: &'a str,
    pub sha: &'a str,
    pub pull: Option<&'a Pull>,
}

enum Found {
    Nothing,
    Mistake(String),
    Pipeline(Pipeline),
}

async fn look(state: &AppState, repo: &Repo, sha: &str) -> ApiResult<Found> {
    let Some((_, file)) = state.git.file(repo.id, sha, pipeline::FILE).await? else {
        return Ok(Found::Nothing);
    };
    if file.bytes.len() > 256 * 1024 {
        return Ok(Found::Mistake("the file is too large".into()));
    }
    let text = String::from_utf8_lossy(&file.bytes);
    Ok(match Pipeline::parse(&text) {
        Ok(pipeline) => Found::Pipeline(pipeline),
        Err(mistake) => Found::Mistake(mistake),
    })
}

async fn open_pull(state: &AppState, repo: &Repo, branch: &str) -> ApiResult<Option<Pull>> {
    let filter = doc! { "repo_id": repo.id, "status": "open", "source": branch };
    Ok(state
        .db
        .pulls()
        .find_one(filter)
        .sort(doc! { "number": -1 })
        .await?)
}

/// Starts what a push asks for: a run for the branch, or one for its open pull request.
pub async fn after_push(
    state: &AppState,
    project: &Project,
    repo: &Repo,
    user: &User,
    update: &Update,
    branch: &str,
) -> ApiResult<()> {
    let found = look(state, repo, &update.new).await?;
    if matches!(found, Found::Nothing) {
        return Ok(());
    }
    let pull = open_pull(state, repo, branch).await?;
    let start = |trigger| Start {
        trigger,
        branch,
        sha: &update.new,
        pull: pull.as_ref(),
    };
    match &found {
        Found::Pipeline(pipeline) if !pipeline.runs_on_push(branch) => {
            let wanted = pull
                .as_ref()
                .is_some_and(|pull| pipeline.runs_on_pull(&pull.target));
            if wanted {
                begin(state, project, repo, user, start(Trigger::Pull), found).await?;
            }
        }
        _ => {
            begin(state, project, repo, user, start(Trigger::Push), found).await?;
        }
    }
    Ok(())
}

/// Starts a run for a pull request that was just opened, unless its commit has one already.
pub async fn after_pull(
    state: &AppState,
    project: &Project,
    repo: &Repo,
    user: &User,
    pull: &Pull,
) -> ApiResult<()> {
    let had = doc! { "repo_id": repo.id, "sha": &pull.head };
    if state.db.runs().find_one(had).await?.is_some() {
        return Ok(());
    }
    let found = look(state, repo, &pull.head).await?;
    if let Found::Pipeline(pipeline) = &found
        && pipeline.runs_on_pull(&pull.target)
    {
        let start = Start {
            trigger: Trigger::Pull,
            branch: &pull.source,
            sha: &pull.head,
            pull: Some(pull),
        };
        begin(state, project, repo, user, start, found).await?;
    }
    Ok(())
}

/// Starts a run because someone asked for it.
pub async fn by_hand(
    state: &AppState,
    project: &Project,
    repo: &Repo,
    user: &User,
    branch: &str,
    sha: &str,
) -> ApiResult<Run> {
    let found = look(state, repo, sha).await?;
    if matches!(found, Found::Nothing) {
        return Err(crate::error::bad(format!(
            "There is no {} file here.",
            pipeline::FILE
        )));
    }
    let pull = open_pull(state, repo, branch).await?;
    let start = Start {
        trigger: Trigger::Manual,
        branch,
        sha,
        pull: pull.as_ref(),
    };
    begin(state, project, repo, user, start, found).await
}

async fn begin(
    state: &AppState,
    project: &Project,
    repo: &Repo,
    user: &User,
    start: Start<'_>,
    found: Found,
) -> ApiResult<Run> {
    let db = &state.db;
    let title = state.git.log(repo.id, &[start.sha], "", 0, 1).await?;
    let title = title
        .into_iter()
        .next()
        .map(|commit| commit.subject)
        .unwrap_or_default();
    let now = DateTime::now();
    let (name, mistake, jobs) = match found {
        Found::Pipeline(pipeline) => (pipeline.name, None, pipeline.jobs),
        Found::Mistake(mistake) => (pipeline::FILE.into(), Some(mistake), vec![]),
        Found::Nothing => return Err(ApiError::Internal("a run without a pipeline".into())),
    };
    let run = Run {
        id: ObjectId::new(),
        org_id: project.org_id,
        project_id: project.id,
        repo_id: repo.id,
        repo: repo.name.clone(),
        number: db.next_run(project.id).await?,
        name,
        title,
        branch: start.branch.to_owned(),
        sha: start.sha.to_owned(),
        trigger: start.trigger,
        pull: start.pull.map(|pull| pull.number),
        status: if mistake.is_some() {
            Progress::Failed
        } else {
            Progress::Queued
        },
        error: mistake,
        started_by: user.id,
        started_by_name: user.name.clone(),
        created_at: now,
        finished_at: None,
    };
    let mut ops = Vec::new();
    for (position, job) in jobs.into_iter().enumerate() {
        let status = if job.runs_for(start.branch) {
            Progress::Waiting
        } else {
            Progress::Skipped
        };
        if let Some(name) = &job.environment {
            // An environment comes into being when something is first sent there.
            db.environments()
                .update_one(
                    doc! { "project_id": project.id, "name": name },
                    doc! { "$setOnInsert": {
                        "_id": ObjectId::new(), "approvers": [], "branches": [],
                    } },
                )
                .upsert(true)
                .await?;
        }
        let steps = job.spec.steps.iter().map(|step| StepState {
            name: step.name.clone(),
            status: Progress::Waiting,
            started_at: None,
            finished_at: None,
        });
        ops.push(Op::Insert(
            JOBS,
            to_document(&RunJob {
                id: ObjectId::new(),
                org_id: project.org_id,
                project_id: project.id,
                run_id: run.id,
                run: run.number,
                position: position as i32,
                key: job.key,
                needs: job.needs,
                environment: job.environment,
                runs_on: job.spec.runs_on.clone(),
                steps: steps.collect(),
                spec: job.spec,
                status,
                error: None,
                approved_by: None,
                runner_id: None,
                runner: None,
                payer: None,
                token: None,
                log_bytes: 0,
                queued_at: None,
                heard_at: None,
                started_at: None,
                finished_at: None,
            })?,
        ));
    }
    ops.push(Op::Insert(RUNS, to_document(&run)?));
    ops.push(live::run_changed(project.id, run.number));
    db.write_all(&ops).await?;
    advance(state, run.id).await?;
    Ok(run)
}

pub async fn jobs_of(db: &Db, run: ObjectId) -> ApiResult<Vec<RunJob>> {
    let jobs = db
        .jobs()
        .find(doc! { "run_id": run })
        .sort(doc! { "position": 1 })
        .await?;
    Ok(jobs.try_collect().await?)
}

/// What happens to a job once all the jobs it needs are done.
fn next(job: &RunJob, jobs: &[RunJob], environment: Option<&Environment>, branch: &str) -> Next {
    let needed = |key: &String| {
        jobs.iter()
            .find(|other| other.key == *key)
            .map(|o| o.status)
    };
    let needed: Vec<Progress> = job.needs.iter().filter_map(needed).collect();
    if needed.iter().any(|status| !status.is_finished()) {
        return Next::Wait;
    }
    if needed.iter().any(|status| *status != Progress::Passed) {
        return Next::Become(Progress::Skipped, None);
    }
    match environment {
        Some(e) if !e.branches.is_empty() && !pipeline::covers(&e.branches, branch) => {
            let reason = format!("{} only takes {}.", e.name, e.branches.join(", "));
            Next::Become(Progress::Failed, Some(reason))
        }
        Some(e) if !e.approvers.is_empty() => Next::Become(Progress::Approval, None),
        _ => Next::Become(Progress::Queued, None),
    }
}

enum Next {
    Wait,
    Become(Progress, Option<String>),
}

/// How a whole run stands, going by its jobs.
fn overall(jobs: &[RunJob]) -> Progress {
    let any = |status| jobs.iter().any(|job| job.status == status);
    let started = jobs.iter().any(|job| job.started_at.is_some());
    if any(Progress::Running) || (started && (any(Progress::Queued) || any(Progress::Waiting))) {
        Progress::Running
    } else if any(Progress::Queued) || any(Progress::Waiting) {
        Progress::Queued
    } else if any(Progress::Approval) {
        Progress::Approval
    } else if any(Progress::Failed) {
        Progress::Failed
    } else if any(Progress::Canceled) {
        Progress::Canceled
    } else {
        Progress::Passed
    }
}

/// Moves a run on as far as it can go by itself. Safe to call at any time and more than once.
pub async fn advance(state: &AppState, run_id: ObjectId) -> ApiResult<()> {
    let db = &state.db;
    let Some(run) = db.runs().find_one(doc! { "_id": run_id }).await? else {
        return Ok(());
    };
    if run.error.is_some() {
        return Ok(());
    }
    let mut jobs = jobs_of(db, run_id).await?;
    loop {
        let mut changed = false;
        for job in jobs.iter().filter(|job| job.status == Progress::Waiting) {
            let environment = match &job.environment {
                Some(name) => {
                    let filter = doc! { "project_id": run.project_id, "name": name };
                    db.environments().find_one(filter).await?
                }
                None => None,
            };
            let Next::Become(status, error) = next(job, &jobs, environment.as_ref(), &run.branch)
            else {
                continue;
            };
            let now = DateTime::now();
            let mut set = doc! { "status": to_bson(&status)?, "error": error, "queued_at": now };
            if status.is_finished() {
                set.insert("finished_at", now);
            }
            // Someone else may have moved it on at the same time.
            let still = doc! { "_id": job.id, "status": "waiting" };
            db.jobs().update_one(still, doc! { "$set": set }).await?;
            if let (Progress::Approval, Some(environment)) = (status, &environment) {
                ask_for_approval(state, &run, job, environment).await?;
            }
            changed = true;
        }
        if !changed {
            break;
        }
        jobs = jobs_of(db, run_id).await?;
    }

    let status = overall(&jobs);
    let mut ops = vec![live::run_changed(run.project_id, run.number)];
    if status != run.status {
        let mut set = doc! { "status": to_bson(&status)? };
        set.insert("finished_at", status.is_finished().then(DateTime::now));
        let same = doc! { "_id": run_id, "status": to_bson(&run.status)? };
        ops.push(Op::UpdateOne(RUNS, same, doc! { "$set": set }));
        // Good news can wait for whoever looks; a failure should find its author.
        if status == Progress::Failed {
            ops.extend(tell_about(state, &run, Reason::Failed, vec![run.started_by], None).await?);
        }
    }
    match db.write_all(&ops).await {
        // Another call got there first, and has seen at least as much.
        Err(ApiError::Conflict(_)) => Ok(()),
        other => other,
    }
}

/// Notifications about a run. Unlike others these also go to whoever caused it, because it
/// is the server that has something to say.
async fn tell_about(
    state: &AppState,
    run: &Run,
    reason: Reason,
    people: Vec<ObjectId>,
    detail: Option<&str>,
) -> ApiResult<Vec<Op>> {
    let db = &state.db;
    let Some(project) = db
        .projects()
        .find_one(doc! { "_id": run.project_id })
        .await?
    else {
        return Ok(vec![]);
    };
    let about = About {
        number: 0,
        title: &run.title,
        label: Some(format!("{} #{}", run.name, run.number)),
        link: Some(format!("pipelines/{}", run.number)),
    };
    let pipelines = User::system("Pipelines");
    let people = people.into_iter().map(|id| (id, reason));
    tell(db, &project, &about, &pipelines, people, detail).await
}

async fn ask_for_approval(
    state: &AppState,
    run: &Run,
    job: &RunJob,
    environment: &Environment,
) -> ApiResult<()> {
    let detail = format!("{} wants to go to {}", job.key, environment.name);
    let people = environment.approvers.clone();
    let ops = tell_about(state, run, Reason::Approval, people, Some(&detail)).await?;
    state.db.write_all(&ops).await
}

/// Ends all jobs of a run that are not finished. Their runners notice when they next report.
pub async fn cancel(state: &AppState, run: &Run) -> ApiResult<()> {
    let now = DateTime::now();
    let unfinished = doc! { "run_id": run.id, "status": { "$nin": FINISHED.as_slice() } };
    let set = doc! { "status": "canceled", "finished_at": now, "token": Bson::Null };
    state
        .db
        .jobs()
        .update_many(unfinished, doc! { "$set": set })
        .await?;
    advance(state, run.id).await
}

/// Fails jobs whose runner has gone silent, and deletes artifacts that have had their time.
/// Runs for as long as the server does.
pub async fn watch(state: AppState) {
    loop {
        tokio::time::sleep(SWEEP).await;
        if let Err(error) = sweep(&state, SILENCE).await {
            tracing::error!(?error, "could not look after pipelines");
        }
    }
}

pub async fn sweep(state: &AppState, silence: Duration) -> ApiResult<()> {
    let db = &state.db;
    let now = DateTime::now();
    let before = DateTime::from_millis(now.timestamp_millis() - silence.as_millis() as i64);
    let silent = doc! { "status": "running", "heard_at": { "$lte": before } };
    let lost: Vec<RunJob> = db.jobs().find(silent.clone()).await?.try_collect().await?;
    for job in lost {
        let mut still = silent.clone();
        still.insert("_id", job.id);
        let set = doc! {
            "status": "failed", "finished_at": now, "token": Bson::Null,
            "error": "The runner stopped answering.",
        };
        db.jobs().update_one(still, doc! { "$set": set }).await?;
        advance(state, job.run_id).await?;
    }
    let expired = doc! { "expires_at": { "$lte": now } };
    let expired: Vec<Kept> = db
        .kept_files()
        .find(expired)
        .limit(100)
        .await?
        .try_collect()
        .await?;
    for file in expired {
        let ops = [
            Op::DeleteOne(KEPT, doc! { "_id": file.id }),
            give_back(file.org_id, file.size),
        ];
        db.write_all(&ops).await?;
        db.delete_files(&[file.id]).await;
    }
    Ok(())
}
