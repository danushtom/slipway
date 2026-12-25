//! Repositories, and looking around in them.

use std::collections::HashMap;

use axum::{
    Json,
    extract::State,
    http::{
        HeaderName, StatusCode,
        header::{CONTENT_DISPOSITION, CONTENT_TYPE},
    },
    response::IntoResponse,
};
use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc, oid::ObjectId, to_bson, to_document};
use serde::{Deserialize, Serialize};

use super::{Body, Page, Path, Query, iso, photos::image_type, text};
use crate::{
    AppState, audit,
    auth::{CurrentUser, project_for},
    code,
    db::{CODE_LINKS, JOBS, ORGS, Op, PULL_COMMENTS, PULLS, REPOS, RUNS, stale},
    error::{ApiError, ApiResult, bad},
    git::{Branch, Commit, Entry, FileDiff, clean_path, is_ref_name},
    live,
    models::{BranchRule, Project, Pull, PullStatus, Repo, Role, User},
    routes::git_http::Update,
    store::percent_encode,
};

const MAX_REPOS: u64 = 50;
/// Largest file that is shown in the page. Larger ones can be downloaded up to the limit
/// for reading from Git.
const MAX_SHOWN: usize = 1024 * 1024;
const PAGE: usize = 30;
const MISSING: ApiError = ApiError::NotFound("Repository not found.");
const NO_VERSION: ApiError = ApiError::NotFound("There is no such branch, tag or commit.");

#[derive(Serialize)]
pub struct RepoView {
    name: String,
    description: String,
    default_branch: String,
    size: i64,
    rules: Vec<BranchRule>,
    created_at: String,
}

impl From<Repo> for RepoView {
    fn from(r: Repo) -> Self {
        Self {
            name: r.name,
            description: r.description,
            default_branch: r.default_branch,
            size: r.size,
            rules: r.rules,
            created_at: iso(r.created_at),
        }
    }
}

#[derive(Deserialize)]
pub struct NewRepo {
    name: String,
    #[serde(default)]
    description: String,
    /// Starts with a README, so that it can be cloned and looked at right away.
    #[serde(default)]
    readme: bool,
}

#[derive(Deserialize)]
pub struct RepoPatch {
    description: Option<String>,
    default_branch: Option<String>,
    rules: Option<Vec<BranchRule>>,
}

#[derive(Deserialize)]
pub struct At {
    /// Branch, tag or commit. The default branch if left out.
    version: Option<String>,
    #[serde(default)]
    path: String,
    /// `next` from the previous page.
    after: Option<String>,
}

type Address = Path<(String, String, String)>;

/// Finds a repository the person may use.
pub async fn open(
    state: &AppState,
    user: &User,
    (org, key, name): &(String, String, String),
    needed: Role,
) -> ApiResult<(Project, Repo)> {
    let project = project_for(&state.db, user, org, key, needed).await?;
    let filter = doc! { "project_id": project.id, "name": name.to_lowercase() };
    let repo = state.db.repos().find_one(filter).await?.ok_or(MISSING)?;
    Ok((project, repo))
}

async fn commit_at(state: &AppState, repo: &Repo, at: &At) -> ApiResult<String> {
    let name = at.version.as_deref().unwrap_or(&repo.default_branch);
    state.git.resolve(repo.id, name).await?.ok_or(NO_VERSION)
}

fn repo_name(value: &str) -> ApiResult<String> {
    let name = value.trim().to_lowercase();
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c);
    let fine = (1..=60).contains(&name.len())
        && name.chars().all(allowed)
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !name.ends_with('.')
        && !name.ends_with(".git");
    if fine {
        Ok(name)
    } else {
        Err(bad(
            "Name must be 1 to 60 lowercase letters, digits, hyphens, dots or underscores.",
        ))
    }
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
) -> ApiResult<Json<Vec<RepoView>>> {
    let project = project_for(&state.db, &user, &org, &key, Role::Viewer).await?;
    let repos: Vec<Repo> = state
        .db
        .repos()
        .find(doc! { "project_id": project.id })
        .sort(doc! { "name": 1 })
        .await?
        .try_collect()
        .await?;
    Ok(Json(repos.into_iter().map(Into::into).collect()))
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key)): Path<(String, String)>,
    Body(input): Body<NewRepo>,
) -> ApiResult<(StatusCode, Json<RepoView>)> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Member).await?;
    let repo = Repo {
        id: ObjectId::new(),
        org_id: project.org_id,
        project_id: project.id,
        name: repo_name(&input.name)?,
        description: text(&input.description, "Description", 0, 300)?,
        default_branch: "main".into(),
        size: 0,
        last_pull: 0,
        rules: vec![],
        created_at: DateTime::now(),
    };
    let same = doc! { "project_id": project.id, "name": &repo.name };
    if db.repos().find_one(same).await?.is_some() {
        return Err(ApiError::Conflict(format!(
            "There already is a repository {}.",
            repo.name
        )));
    }
    if db
        .repos()
        .count_documents(doc! { "project_id": project.id })
        .await?
        >= MAX_REPOS
    {
        return Err(bad(format!(
            "A project can have at most {MAX_REPOS} repositories."
        )));
    }

    // The files come first. A repository without a record is swept up later; a record
    // without files would be broken for good.
    let ready = async {
        state.git.create(repo.id, &repo.default_branch).await?;
        if input.readme {
            let readme = format!("# {}\n\n{}\n", repo.name, repo.description);
            let author = (user.name.as_str(), user.email.as_str());
            let files = [("README.md", readme.as_str())];
            state
                .git
                .first_commit(repo.id, &repo.default_branch, &files, author)
                .await?;
        }
        db.write_all(&[
            Op::Insert(REPOS, to_document(&repo)?),
            audit::note(
                project.org_id,
                &user,
                "repo.created",
                format!("{} in {}", repo.name, project.key),
            ),
            live::code_changed(project.id),
        ])
        .await
    };
    if let Err(error) = ready.await {
        state.git.delete(repo.id).await;
        return Err(error);
    }
    code::measure(&state, repo.id).await?;
    Ok((StatusCode::CREATED, Json(repo.into())))
}

pub async fn show(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
) -> ApiResult<Json<RepoView>> {
    let (_, repo) = open(&state, &user, &address, Role::Viewer).await?;
    Ok(Json(repo.into()))
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
    Body(input): Body<RepoPatch>,
) -> ApiResult<Json<RepoView>> {
    let (project, mut repo) = open(&state, &user, &address, Role::Admin).await?;
    if let Some(description) = input.description {
        repo.description = text(&description, "Description", 0, 300)?;
    }
    if let Some(branch) = input.default_branch {
        let branches = state.git.refs(repo.id, "refs/heads").await?;
        if !branches.iter().any(|b| b.name == branch) {
            return Err(bad("There is no such branch."));
        }
        let head = format!("refs/heads/{branch}");
        state
            .git
            .run(repo.id, &["symbolic-ref", "HEAD", &head], b"")
            .await?;
        repo.default_branch = branch;
    }
    if let Some(rules) = input.rules {
        repo.rules = check_rules(rules)?;
    }
    let set = doc! {
        "description": &repo.description,
        "default_branch": &repo.default_branch,
        "rules": to_bson(&repo.rules)?,
    };
    state
        .db
        .write_all(&[
            Op::UpdateOne(REPOS, doc! { "_id": repo.id }, doc! { "$set": set }),
            audit::note(
                project.org_id,
                &user,
                "repo.changed",
                format!("{} in {}", repo.name, project.key),
            ),
            live::code_changed(project.id),
        ])
        .await?;
    Ok(Json(repo.into()))
}

fn check_rules(mut rules: Vec<BranchRule>) -> ApiResult<Vec<BranchRule>> {
    if rules.len() > 50 {
        return Err(bad("A repository can have at most 50 branch rules."));
    }
    for rule in &mut rules {
        rule.branch = rule.branch.trim().to_owned();
        let plain = rule.branch.strip_suffix("/*").unwrap_or(&rule.branch);
        if !is_ref_name(plain) {
            return Err(bad(format!(
                "\"{}\" is not a branch or a folder.",
                rule.branch
            )));
        }
        if !(0..=10).contains(&rule.approvals) {
            return Err(bad("Choose from 0 to 10 approvals."));
        }
    }
    let mut names: Vec<_> = rules.iter().map(|rule| &rule.branch).collect();
    names.sort_unstable();
    if names.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(bad("Each branch can have only one rule."));
    }
    Ok(rules)
}

/// Deletes a repository with its whole history.
pub async fn remove(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
) -> ApiResult<StatusCode> {
    let (project, repo) = open(&state, &user, &address, Role::Admin).await?;
    let unfinished = doc! { "repo_id": repo.id, "finished_at": null };
    let unfinished = state.db.runs().distinct("_id", unfinished).await?;
    let give_back = doc! { "$inc": { "storage_bytes": -repo.size } };
    state
        .db
        .write_all(&[
            Op::DeleteOne(REPOS, doc! { "_id": repo.id, "size": repo.size }),
            audit::note(
                project.org_id,
                &user,
                "repo.deleted",
                format!("{} in {}", repo.name, project.key),
            ),
            Op::DeleteMany(CODE_LINKS, doc! { "repo_id": repo.id }),
            Op::DeleteMany(PULLS, doc! { "repo_id": repo.id }),
            Op::DeleteMany(PULL_COMMENTS, doc! { "repo_id": repo.id }),
            // Its runs stay as a record, but nothing may be waiting to run any more.
            Op::UpdateMany(
                RUNS,
                doc! { "repo_id": repo.id, "finished_at": null },
                doc! { "$set": { "status": "canceled", "finished_at": DateTime::now() } },
            ),
            Op::UpdateMany(
                JOBS,
                doc! { "run_id": { "$in": unfinished }, "finished_at": null },
                doc! { "$set": { "status": "canceled", "finished_at": DateTime::now() } },
            ),
            Op::UpdateOne(ORGS, doc! { "_id": repo.org_id }, give_back),
            live::code_changed(project.id),
        ])
        .await?;
    state.git.delete(repo.id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct BranchView {
    #[serde(flatten)]
    branch: Branch,
    /// Commits it has that the default branch lacks, and the other way round.
    ahead: u32,
    behind: u32,
    /// Whether changes have to go through a pull request.
    protected: bool,
}

#[derive(Serialize)]
pub struct Versions {
    branches: Vec<BranchView>,
    tags: Vec<Branch>,
}

pub async fn versions(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
) -> ApiResult<Json<Versions>> {
    let (_, repo) = open(&state, &user, &address, Role::Viewer).await?;
    let mut distances = match state.git.branch(repo.id, &repo.default_branch).await? {
        Some(from) => state.git.distances(repo.id, &from).await?,
        None => HashMap::new(),
    };
    let branches = state.git.refs(repo.id, "refs/heads").await?;
    let branches = branches.into_iter().map(|branch| {
        let (ahead, behind) = distances.remove(&branch.name).unwrap_or_default();
        let protected = code::rule_for(&repo, &branch.name).is_some();
        BranchView {
            branch,
            ahead,
            behind,
            protected,
        }
    });
    Ok(Json(Versions {
        branches: branches.collect(),
        tags: state.git.refs(repo.id, "refs/tags").await?,
    }))
}

#[derive(Deserialize)]
pub struct NewBranch {
    name: String,
    /// Branch, tag or commit to start from.
    from: String,
}

pub async fn create_branch(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
    Body(input): Body<NewBranch>,
) -> ApiResult<StatusCode> {
    let (_, repo) = open(&state, &user, &address, Role::Member).await?;
    let name = input.name.trim();
    if !is_ref_name(name) {
        return Err(bad("That name can't be used for a branch."));
    }
    let from = state
        .git
        .resolve(repo.id, &input.from)
        .await?
        .ok_or(NO_VERSION)?;
    let update = Update {
        old: code::NOTHING.into(),
        new: from,
        name: format!("refs/heads/{name}"),
    };
    // Git also refuses when there is a folder of that name, or the other way round.
    if !state
        .git
        .set_ref(repo.id, &update.name, &update.new, &update.old)
        .await?
    {
        return Err(ApiError::Conflict(format!(
            "There already is a branch {name}."
        )));
    }
    code::pushed(&state, &repo, &user, &[update]).await?;
    Ok(StatusCode::CREATED)
}

#[derive(Deserialize)]
pub struct Named {
    name: String,
}

pub async fn delete_branch(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
    Query(branch): Query<Named>,
) -> ApiResult<StatusCode> {
    let (_, repo) = open(&state, &user, &address, Role::Member).await?;
    let old = state
        .git
        .branch(repo.id, &branch.name)
        .await?
        .ok_or(NO_VERSION)?;
    let update = Update {
        old,
        new: code::NOTHING.into(),
        name: format!("refs/heads/{}", branch.name),
    };
    let updates = [update];
    if let Some((_, reason)) = code::refused(&state, &repo, &updates).await?.first() {
        return Err(bad(format!("{} was not deleted: {reason}.", branch.name)));
    }
    if !state
        .git
        .delete_ref(repo.id, &updates[0].name, &updates[0].old)
        .await?
    {
        return Err(stale());
    }
    code::pushed(&state, &repo, &user, &updates).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct Folder {
    sha: String,
    entries: Vec<Entry>,
    /// The last commit that changed something in here.
    last_commit: Option<Commit>,
}

pub async fn tree(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
    Query(at): Query<At>,
) -> ApiResult<Json<Folder>> {
    let (_, repo) = open(&state, &user, &address, Role::Viewer).await?;
    let sha = commit_at(&state, &repo, &at).await?;
    let path = clean_path(&at.path)?;
    let entries = state.git.tree(repo.id, &sha, &path).await?;
    let entries = entries.ok_or(ApiError::NotFound("There is no such folder."))?;
    let last_commit = state
        .git
        .log(repo.id, &[&sha], &path, 0, 1)
        .await?
        .into_iter()
        .next();
    Ok(Json(Folder {
        sha,
        entries,
        last_commit,
    }))
}

#[derive(Serialize)]
pub struct FileView {
    sha: String,
    size: u64,
    /// The text, or nothing for pictures, other binary files and very large ones.
    text: Option<String>,
    is_image: bool,
    last_commit: Option<Commit>,
}

pub async fn file(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
    Query(at): Query<At>,
) -> ApiResult<Json<FileView>> {
    let (_, repo) = open(&state, &user, &address, Role::Viewer).await?;
    let sha = commit_at(&state, &repo, &at).await?;
    let path = clean_path(&at.path)?;
    let found = state.git.file(repo.id, &sha, &path).await?;
    let (size, contents) = found.ok_or(ApiError::NotFound("There is no such file."))?;
    let is_image = image_type(&contents.bytes).is_some();
    // The same sign Git goes by: text has no zero bytes.
    let is_text = !contents.bytes.iter().take(8000).any(|b| *b == 0);
    let shown = is_text && !is_image && contents.bytes.len() <= MAX_SHOWN;
    let last_commit = state
        .git
        .log(repo.id, &[&sha], &path, 0, 1)
        .await?
        .into_iter()
        .next();
    Ok(Json(FileView {
        sha,
        size,
        text: shown.then(|| String::from_utf8_lossy(&contents.bytes).into_owned()),
        is_image,
        last_commit,
    }))
}

/// The file itself. As with attachments, only pictures open in the browser.
pub async fn raw(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
    Query(at): Query<At>,
) -> ApiResult<impl IntoResponse> {
    let (_, repo) = open(&state, &user, &address, Role::Viewer).await?;
    let sha = commit_at(&state, &repo, &at).await?;
    let path = clean_path(&at.path)?;
    let found = state.git.file(repo.id, &sha, &path).await?;
    let (_, contents) = found.ok_or(ApiError::NotFound("There is no such file."))?;
    if contents.cut {
        return Err(bad(
            "This file is too large to download here. Clone the repository instead.",
        ));
    }
    let image = image_type(&contents.bytes);
    let name = percent_encode(path.rsplit('/').next().unwrap_or("file"));
    let way = if image.is_some() {
        "inline"
    } else {
        "attachment"
    };
    let headers: [(HeaderName, String); 2] = [
        (
            CONTENT_TYPE,
            image.unwrap_or("application/octet-stream").into(),
        ),
        (
            CONTENT_DISPOSITION,
            format!("{way}; filename*=UTF-8''{name}"),
        ),
    ];
    Ok((headers, contents.bytes))
}

pub async fn commits(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
    Query(at): Query<At>,
) -> ApiResult<Json<Page<Commit>>> {
    let (_, repo) = open(&state, &user, &address, Role::Viewer).await?;
    let path = clean_path(&at.path)?;
    // Later pages stay with the commit the first one started from, so new pushes do not
    // shift the list while someone reads it.
    let (sha, skip) = match &at.after {
        Some(after) => {
            let (sha, skip) = after
                .split_once('.')
                .ok_or_else(|| bad("Page is not valid."))?;
            let skip = skip.parse().map_err(|_| bad("Page is not valid."))?;
            (
                state.git.resolve(repo.id, sha).await?.ok_or(NO_VERSION)?,
                skip,
            )
        }
        None => (commit_at(&state, &repo, &at).await?, 0),
    };
    let mut items = state
        .git
        .log(repo.id, &[&sha], &path, skip, PAGE + 1)
        .await?;
    let next = (items.len() > PAGE).then(|| format!("{sha}.{}", skip + PAGE));
    items.truncate(PAGE);
    Ok(Json(Page { items, next }))
}

#[derive(Serialize)]
pub struct CommitDetail {
    #[serde(flatten)]
    commit: Commit,
    files: Vec<FileDiff>,
    /// Whether there was too much to show.
    cut: bool,
}

pub async fn commit(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, sha)): Path<(String, String, String, String)>,
) -> ApiResult<Json<CommitDetail>> {
    let (_, repo) = open(&state, &user, &(org, key, name), Role::Viewer).await?;
    let sha = state.git.resolve(repo.id, &sha).await?.ok_or(NO_VERSION)?;
    let commit = state
        .git
        .log(repo.id, &[&sha], "", 0, 1)
        .await?
        .into_iter()
        .next();
    let commit = commit.ok_or(NO_VERSION)?;
    let parent = commit.parents.first().map(String::as_str);
    let (files, cut) = state.git.diff(repo.id, parent, &sha).await?;
    Ok(Json(CommitDetail { commit, files, cut }))
}

#[derive(Serialize)]
pub struct LinkView {
    repo: String,
    sha: String,
    title: String,
    author: String,
    at: String,
}

#[derive(Serialize)]
pub struct PullLink {
    repo: String,
    number: i64,
    title: String,
    status: PullStatus,
}

/// The code that belongs to a work item.
#[derive(Serialize)]
pub struct ItemCode {
    /// Commits that mention it, newest first.
    commits: Vec<LinkView>,
    pulls: Vec<PullLink>,
}

pub async fn links(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, number)): Path<(String, String, i64)>,
) -> ApiResult<Json<ItemCode>> {
    let db = &state.db;
    let project = project_for(db, &user, &org, &key, Role::Viewer).await?;
    let rows: Vec<Document> = db
        .code_links()
        .find(doc! { "project_id": project.id, "number": number })
        .sort(doc! { "at": -1 })
        .limit(100)
        .await?
        .try_collect()
        .await?;
    let pulls: Vec<Pull> = db
        .pulls()
        .find(doc! { "project_id": project.id, "items": number })
        .sort(doc! { "_id": -1 })
        .limit(50)
        .await?
        .try_collect()
        .await?;
    let word = |row: &Document, name: &str| row.get_str(name).unwrap_or_default().to_owned();
    let commit = |row: &Document| LinkView {
        repo: word(row, "repo"),
        sha: word(row, "sha"),
        title: word(row, "title"),
        author: word(row, "author"),
        at: word(row, "at"),
    };
    let pull = |pull: Pull| PullLink {
        repo: pull.repo,
        number: pull.number,
        title: pull.title,
        status: pull.status,
    };
    Ok(Json(ItemCode {
        commits: rows.iter().map(commit).collect(),
        pulls: pulls.into_iter().map(pull).collect(),
    }))
}
