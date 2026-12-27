//! What pipelines rely on: environments with their approvals, secrets, and runners.

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{Binary, DateTime, doc, oid::ObjectId, spec::BinarySubtype, to_document};
use serde::{Deserialize, Serialize};

use super::{
    Body, Path, Query, iso, object_id,
    runner::{RUNNER_PREFIX, place},
    text,
};
use crate::{
    AppState, audit,
    auth::{CurrentUser, digest, new_token, org_for, project_for},
    db::{ENVIRONMENTS, Op, RUNNERS, SECRETS},
    error::{ApiError, ApiResult, bad},
    live,
    models::{Environment, OrgRole, Progress, Project, Role, RunJob, Runner, Secret},
    pipeline::{is_name, is_variable},
};

const MAX_SECRETS: u64 = 200;
const MAX_ENVIRONMENTS: u64 = 50;
const MAX_RUNNERS: u64 = 50;

fn in_project(name: &str, project: &Project) -> String {
    format!("{name} in {}", project.key)
}

// ---- Environments ----

#[derive(Serialize)]
pub struct Deployment {
    run: i64,
    job: String,
    status: Progress,
    at: Option<String>,
}

#[derive(Serialize)]
pub struct EnvironmentView {
    name: String,
    approvers: Vec<String>,
    branches: Vec<String>,
    /// What went there last, newest first.
    deployments: Vec<Deployment>,
}

#[derive(Deserialize)]
pub struct EnvironmentInput {
    /// People who may let a job go there. Without any, nobody has to.
    #[serde(default)]
    approvers: Vec<String>,
    /// Branches that may go there, such as "main" or "release/*". Empty means all.
    #[serde(default)]
    branches: Vec<String>,
}

pub async fn environments(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
) -> ApiResult<Json<Vec<EnvironmentView>>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Viewer).await?;
    let filter = doc! { "project_id": project.id };
    let all = db
        .environments()
        .find(filter)
        .sort(doc! { "name": 1 })
        .await?;
    let all: Vec<Environment> = all.try_collect().await?;
    let mut views = Vec::new();
    for environment in all {
        let filter = doc! {
            "project_id": project.id, "environment": &environment.name,
            "started_at": { "$ne": null },
        };
        let last = db
            .jobs()
            .find(filter)
            .sort(doc! { "started_at": -1 })
            .limit(5)
            .await?;
        let last: Vec<RunJob> = last.try_collect().await?;
        let deployment = |job: RunJob| Deployment {
            run: job.run,
            job: job.key,
            status: job.status,
            at: job.finished_at.or(job.started_at).map(iso),
        };
        views.push(EnvironmentView {
            name: environment.name,
            approvers: environment.approvers.iter().map(|id| id.to_hex()).collect(),
            branches: environment.branches,
            deployments: last.into_iter().map(deployment).collect(),
        });
    }
    Ok(Json(views))
}

pub async fn set_environment(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name)): Path<(String, String, String)>,
    Body(input): Body<EnvironmentInput>,
) -> ApiResult<StatusCode> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Admin).await?;
    if !is_name(&name) {
        return Err(bad(
            "A name can have letters, digits, hyphens, dots and underscores.",
        ));
    }
    let approvers = input.approvers.iter().map(|id| object_id(id, "Person"));
    let approvers = approvers.collect::<ApiResult<Vec<_>>>()?;
    if !approvers
        .iter()
        .all(|id| project.members.iter().any(|m| m.user_id == *id))
    {
        return Err(bad("Only people of this project can approve."));
    }
    let branches: Vec<String> = input.branches.iter().map(|b| b.trim().to_owned()).collect();
    if branches.len() > 20 || branches.iter().any(|b| b.is_empty() || b.len() > 200) {
        return Err(bad("One of the branches is not valid."));
    }
    let this = doc! { "project_id": project.id, "name": &name };
    let known = db.environments().find_one(this.clone()).await?;
    let all = doc! { "project_id": project.id };
    if known.is_none() && db.environments().count_documents(all).await? >= MAX_ENVIRONMENTS {
        return Err(bad(format!(
            "A project can have at most {MAX_ENVIRONMENTS} environments."
        )));
    }
    let environment = Environment {
        id: known.map_or_else(ObjectId::new, |known| known.id),
        project_id: project.id,
        name,
        approvers,
        branches,
    };
    db.write_all(&[
        Op::DeleteMany(ENVIRONMENTS, this),
        Op::Insert(ENVIRONMENTS, to_document(&environment)?),
        audit::note(
            project.org_id,
            &user,
            "environment.changed",
            in_project(&environment.name, &project),
        ),
        live::runs_changed(project.id),
    ])
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_environment(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    let project = project_for(&state.db, &user, &org, &key, Role::Admin).await?;
    // Its secrets go too. They were only meant for this place.
    let secrets = doc! { "project_id": project.id, "environment": &name };
    state
        .db
        .write_all(&[
            Op::DeleteMany(
                ENVIRONMENTS,
                doc! { "project_id": project.id, "name": &name },
            ),
            Op::DeleteMany(SECRETS, secrets),
            audit::note(
                project.org_id,
                &user,
                "environment.deleted",
                in_project(&name, &project),
            ),
            live::runs_changed(project.id),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Secrets ----

/// Never holds the secret itself: once saved, nobody can read it here again.
#[derive(Serialize)]
pub struct SecretView {
    name: String,
    environment: Option<String>,
    updated_at: String,
    updated_by: String,
}

#[derive(Deserialize)]
pub struct SecretInput {
    name: String,
    /// Only jobs for this environment get it.
    environment: Option<String>,
    value: String,
}

pub async fn secrets(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
) -> ApiResult<Json<Vec<SecretView>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Admin).await?;
    let order = doc! { "environment": 1, "name": 1 };
    let all = state
        .db
        .secrets()
        .find(doc! { "project_id": project.id })
        .sort(order)
        .await?;
    let all: Vec<Secret> = all.try_collect().await?;
    let view = |s: Secret| SecretView {
        name: s.name,
        environment: s.environment,
        updated_at: iso(s.updated_at),
        updated_by: s.updated_by,
    };
    Ok(Json(all.into_iter().map(view).collect()))
}

pub async fn set_secret(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<SecretInput>,
) -> ApiResult<StatusCode> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Admin).await?;
    if !is_variable(&input.name) {
        return Err(bad(
            "A name can have letters, digits and underscores, such as DEPLOY_KEY.",
        ));
    }
    if input.value.is_empty() || input.value.len() > 32 * 1024 {
        return Err(bad("A secret can be up to 32 KB, and not empty."));
    }
    let environment = input.environment.filter(|name| !name.is_empty());
    if let Some(name) = &environment {
        let there = doc! { "project_id": project.id, "name": name };
        if db.environments().find_one(there).await?.is_none() {
            return Err(ApiError::NotFound("There is no such environment."));
        }
    }
    let same = same_secret(&project, &input.name, environment.as_deref());
    let isnew = db.secrets().find_one(same.clone()).await?.is_none();
    let all = doc! { "project_id": project.id };
    if isnew && db.secrets().count_documents(all).await? >= MAX_SECRETS {
        return Err(bad(format!(
            "A project can have at most {MAX_SECRETS} secrets."
        )));
    }
    let place = place(project.id, environment.as_deref(), &input.name);
    let secret = Secret {
        id: ObjectId::new(),
        project_id: project.id,
        name: input.name,
        environment,
        value: Binary {
            subtype: BinarySubtype::Generic,
            bytes: state.vault.lock(&input.value, &place)?,
        },
        updated_at: DateTime::now(),
        updated_by: user.name.clone(),
    };
    db.write_all(&[
        Op::DeleteMany(SECRETS, same),
        Op::Insert(SECRETS, to_document(&secret)?),
        audit::note(
            project.org_id,
            &user,
            "secret.set",
            in_project(&secret.name, &project),
        ),
        live::runs_changed(project.id),
    ])
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn same_secret(
    project: &Project,
    name: &str,
    environment: Option<&str>,
) -> mongodb::bson::Document {
    doc! { "project_id": project.id, "name": name, "environment": environment }
}

#[derive(Deserialize)]
pub struct Which {
    environment: Option<String>,
}

pub async fn remove_secret(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name)): Path<(String, String, String)>,
    Query(which): Query<Which>,
) -> ApiResult<StatusCode> {
    let project = project_for(&state.db, &user, &org, &key, Role::Admin).await?;
    let same = same_secret(&project, &name, which.environment.as_deref());
    let ops = [
        Op::DeleteMany(SECRETS, same),
        audit::note(
            project.org_id,
            &user,
            "secret.deleted",
            in_project(&name, &project),
        ),
        live::runs_changed(project.id),
    ];
    state.db.write_all(&ops).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Runners ----

#[derive(Serialize)]
pub struct RunnerView {
    id: String,
    name: String,
    labels: Vec<String>,
    version: String,
    created_at: String,
    /// When it last asked for work.
    seen_at: Option<String>,
}

impl From<Runner> for RunnerView {
    fn from(r: Runner) -> Self {
        Self {
            id: r.id.to_hex(),
            name: r.name,
            labels: r.labels,
            version: r.version,
            created_at: iso(r.created_at),
            seen_at: r.seen_at.map(iso),
        }
    }
}

#[derive(Serialize)]
pub struct NewRunnerView {
    #[serde(flatten)]
    about: RunnerView,
    /// Shown this once: only its hash is stored.
    token: String,
}

#[derive(Deserialize)]
pub struct NewRunner {
    name: String,
}

pub async fn runners(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(org): Path<String>,
) -> ApiResult<Json<Vec<RunnerView>>> {
    let org = org_for(&state.db, &user, &org, OrgRole::Admin).await?;
    let all = state
        .db
        .runners()
        .find(doc! { "org_id": org.id })
        .sort(doc! { "name": 1 })
        .await?;
    let all: Vec<Runner> = all.try_collect().await?;
    Ok(Json(all.into_iter().map(Into::into).collect()))
}

pub async fn add_runner(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(org): Path<String>,
    Body(input): Body<NewRunner>,
) -> ApiResult<(StatusCode, Json<NewRunnerView>)> {
    let db = &state.db;
    let org = org_for(db, &user, &org, OrgRole::Admin).await?;
    if db
        .runners()
        .count_documents(doc! { "org_id": org.id })
        .await?
        >= MAX_RUNNERS
    {
        return Err(bad(format!(
            "An organisation can have at most {MAX_RUNNERS} runners."
        )));
    }
    let token = format!("{RUNNER_PREFIX}{}", new_token());
    let runner = Runner {
        id: ObjectId::new(),
        org_id: Some(org.id),
        name: text(&input.name, "Name", 1, 60)?,
        token: digest(&token),
        labels: vec![],
        version: String::new(),
        created_at: DateTime::now(),
        seen_at: None,
    };
    db.write_all(&[
        Op::Insert(RUNNERS, to_document(&runner)?),
        audit::note(org.id, &user, "runner.added", &runner.name),
    ])
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(NewRunnerView {
            about: runner.into(),
            token,
        }),
    ))
}

pub async fn remove_runner(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let org = org_for(&state.db, &user, &org, OrgRole::Admin).await?;
    let filter = doc! { "_id": object_id(&id, "Runner")?, "org_id": org.id };
    if let Some(runner) = state.db.runners().find_one(filter).await? {
        state
            .db
            .write_all(&[
                Op::DeleteMany(RUNNERS, doc! { "_id": runner.id }),
                audit::note(org.id, &user, "runner.removed", runner.name),
            ])
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}
