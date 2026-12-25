//! Pull requests: proposing a branch, talking about it, reviewing it and merging it.

use axum::{Json, extract::State, http::StatusCode};
use futures_util::TryStreamExt;
use mongodb::bson::{Bson, DateTime, Document, doc, oid::ObjectId, to_bson, to_document};
use serde::{Deserialize, Serialize};

use super::{
    Body, Page, Path, Query, cut_page, discussion::mentioned, iso, items, object_id, repos::open,
    text,
};
use crate::{
    AppState,
    auth::{CurrentUser, can_open, project_access},
    code::{self, mentioned_items, rule_for},
    db::{Op, PULL_COMMENTS, PULLS, stale},
    error::{ApiError, ApiResult, bad},
    git::{Commit, FileDiff},
    live,
    models::{
        Place, Progress, Project, Pull, PullComment, PullStatus, Reason, Repo, Reviewer, Role,
        User, Vote,
    },
    notify::{About, tell},
    routes::git_http::Update,
    runs,
};

const MISSING: ApiError = ApiError::NotFound("Pull request not found.");
const MAX_COMMITS: usize = 100;
const MAX_COMMENTS: i64 = 1000;
const MAX_ITEMS: usize = 50;
const MAX_REVIEWERS: usize = 20;

type Address = Path<(String, String, String)>;
type PullAddress = Path<(String, String, String, i64)>;

#[derive(Serialize)]
pub struct ReviewerView {
    user_id: String,
    vote: Option<Vote>,
}

#[derive(Serialize)]
pub struct PullView {
    number: i64,
    title: String,
    source: String,
    target: String,
    status: PullStatus,
    draft: bool,
    author_id: String,
    author_name: String,
    reviewers: Vec<ReviewerView>,
    items: Vec<i64>,
    comment_count: i64,
    created_at: String,
    updated_at: String,
    closed_at: Option<String>,
    closed_by: Option<String>,
    merge_sha: Option<String>,
}

impl From<&Pull> for PullView {
    fn from(p: &Pull) -> Self {
        let reviewer = |r: &Reviewer| ReviewerView {
            user_id: r.user_id.to_hex(),
            vote: r.vote,
        };
        Self {
            number: p.number,
            title: p.title.clone(),
            source: p.source.clone(),
            target: p.target.clone(),
            status: p.status,
            draft: p.draft,
            author_id: p.author_id.to_hex(),
            author_name: p.author_name.clone(),
            reviewers: p.reviewers.iter().map(reviewer).collect(),
            items: p.items.clone(),
            comment_count: p.comment_count,
            created_at: iso(p.created_at),
            updated_at: iso(p.updated_at),
            closed_at: p.closed_at.map(iso),
            closed_by: p.closed_by.clone(),
            merge_sha: p.merge_sha.clone(),
        }
    }
}

/// Something that has to be true before a pull request can be merged.
#[derive(Serialize)]
pub struct Check {
    label: String,
    ok: bool,
}

#[derive(Serialize)]
pub struct PullDetail {
    #[serde(flatten)]
    summary: PullView,
    description: String,
    /// The newest commit of the source branch.
    head: String,
    checks: Vec<Check>,
    /// Files that both branches changed in ways that do not fit together.
    conflicts: Vec<String>,
    /// Whether the branches still exist.
    source_exists: bool,
    target_exists: bool,
}

#[derive(Deserialize)]
pub struct ListParams {
    status: Option<PullStatus>,
    after: Option<i64>,
}

#[derive(Deserialize)]
pub struct NewPull {
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    mentions: Vec<String>,
    source: String,
    target: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    reviewers: Vec<String>,
    #[serde(default)]
    items: Vec<i64>,
}

#[derive(Deserialize)]
pub struct PullPatch {
    title: Option<String>,
    description: Option<String>,
    #[serde(default)]
    mentions: Vec<String>,
    draft: Option<bool>,
    reviewers: Option<Vec<String>>,
    items: Option<Vec<i64>>,
    /// "closed" to give up on it, "open" to take it up again.
    status: Option<PullStatus>,
}

pub async fn find(state: &AppState, repo: &Repo, number: i64) -> ApiResult<Pull> {
    let filter = doc! { "repo_id": repo.id, "number": number };
    state.db.pulls().find_one(filter).await?.ok_or(MISSING)
}

fn about<'a>(repo: &Repo, pull: &'a Pull) -> About<'a> {
    About {
        number: 0,
        title: &pull.title,
        label: Some(format!("{} !{}", repo.name, pull.number)),
        link: Some(format!("code/{}/pulls/{}", repo.name, pull.number)),
    }
}

pub async fn list(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
    Query(params): Query<ListParams>,
) -> ApiResult<Json<Page<PullView>>> {
    const LIMIT: usize = 30;
    let (_, repo) = open(&state, &user, &address, Role::Viewer).await?;
    let mut filter = doc! { "repo_id": repo.id };
    if let Some(status) = params.status {
        filter.insert("status", to_bson(&status)?);
    }
    if let Some(after) = params.after {
        filter.insert("number", doc! { "$lt": after });
    }
    let mut rows: Vec<Pull> = state
        .db
        .pulls()
        .find(filter)
        .sort(doc! { "number": -1 })
        .limit(LIMIT as i64 + 1)
        .await?
        .try_collect()
        .await?;
    let next = cut_page(&mut rows, LIMIT, |pull| pull.number.to_string());
    Ok(Json(Page {
        items: rows.iter().map(Into::into).collect(),
        next,
    }))
}

// ---- Comparing ----

#[derive(Deserialize)]
pub struct Between {
    source: String,
    target: String,
}

#[derive(Serialize)]
pub struct Comparison {
    commits: Vec<Commit>,
    files: Vec<FileDiff>,
    /// Whether there was too much to show.
    cut: bool,
    conflicts: Vec<String>,
}

const NO_BRANCH: ApiError = ApiError::NotFound("One of the branches does not exist.");

async fn branch(state: &AppState, repo: &Repo, name: &str) -> ApiResult<Option<String>> {
    state.git.branch(repo.id, name).await
}

/// What merging one branch into another would bring.
pub async fn compare(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
    Query(between): Query<Between>,
) -> ApiResult<Json<Comparison>> {
    let (_, repo) = open(&state, &user, &address, Role::Viewer).await?;
    let head = branch(&state, &repo, &between.source)
        .await?
        .ok_or(NO_BRANCH)?;
    let target = branch(&state, &repo, &between.target)
        .await?
        .ok_or(NO_BRANCH)?;
    let base = state.git.merge_base(repo.id, &target, &head).await?;
    let (files, cut) = state.git.diff(repo.id, base.as_deref(), &head).await?;
    let without = format!("^{target}");
    let commits = state
        .git
        .log(repo.id, &[&head, &without], "", 0, MAX_COMMITS)
        .await?;
    let conflicts = match base {
        Some(_) => state
            .git
            .merge_tree(repo.id, &target, &head)
            .await?
            .err()
            .unwrap_or_default(),
        None => vec![],
    };
    Ok(Json(Comparison {
        commits,
        files,
        cut,
        conflicts,
    }))
}

/// The two commits whose difference is what the pull request changes.
async fn ends(state: &AppState, repo: &Repo, pull: &Pull) -> ApiResult<(Option<String>, String)> {
    if let Some(base) = &pull.base {
        return Ok((Some(base.clone()), pull.head.clone()));
    }
    let base = match branch(state, repo, &pull.target).await? {
        Some(target) => state.git.merge_base(repo.id, &target, &pull.head).await?,
        None => None,
    };
    Ok((base, pull.head.clone()))
}

#[derive(Serialize)]
pub struct Changes {
    files: Vec<FileDiff>,
    cut: bool,
    head: String,
}

pub async fn files(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, number)): PullAddress,
) -> ApiResult<Json<Changes>> {
    let (_, repo) = open(&state, &user, &(org, key, name), Role::Viewer).await?;
    let pull = find(&state, &repo, number).await?;
    let (base, head) = ends(&state, &repo, &pull).await?;
    let (files, cut) = state.git.diff(repo.id, base.as_deref(), &head).await?;
    Ok(Json(Changes { files, cut, head }))
}

pub async fn commits(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, number)): PullAddress,
) -> ApiResult<Json<Vec<Commit>>> {
    let (_, repo) = open(&state, &user, &(org, key, name), Role::Viewer).await?;
    let pull = find(&state, &repo, number).await?;
    let (base, head) = ends(&state, &repo, &pull).await?;
    let without = base.map(|base| format!("^{base}"));
    let range: Vec<&str> = [Some(head.as_str()), without.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    Ok(Json(
        state.git.log(repo.id, &range, "", 0, MAX_COMMITS).await?,
    ))
}

// ---- Reading one ----

/// What the rule for the target branch asks for, and whether it is there.
async fn checks(state: &AppState, repo: &Repo, pull: &Pull) -> ApiResult<Vec<Check>> {
    let mut checks = Vec::new();
    let voted = |vote| {
        pull.reviewers
            .iter()
            .filter(|r| r.vote == Some(vote))
            .count()
    };
    if voted(Vote::Waiting) > 0 {
        checks.push(Check {
            label: "A reviewer is waiting for changes".into(),
            ok: false,
        });
    }
    let Some(rule) = rule_for(repo, &pull.target) else {
        return Ok(checks);
    };
    if rule.approvals > 0 {
        let (given, needed) = (voted(Vote::Approved), rule.approvals as usize);
        let word = if needed == 1 { "approval" } else { "approvals" };
        checks.push(Check {
            label: format!("{given} of {needed} {word}"),
            ok: given >= needed,
        });
    }
    if rule.needs_item {
        checks.push(Check {
            label: "Linked to a work item".into(),
            ok: !pull.items.is_empty(),
        });
    }
    if rule.needs_run {
        let filter = doc! { "repo_id": repo.id, "sha": &pull.head };
        let last = state
            .db
            .runs()
            .find_one(filter)
            .sort(doc! { "number": -1 })
            .await?;
        let status = last.map(|run| run.status);
        let label = match status {
            Some(Progress::Passed) => "Pipeline passed",
            Some(status) if status.is_finished() => "Pipeline did not pass",
            Some(_) => "Pipeline is not finished",
            None => "Pipeline has not run",
        };
        checks.push(Check {
            label: label.into(),
            ok: status == Some(Progress::Passed),
        });
    }
    if rule.needs_resolved {
        let open = doc! {
            "pull_id": pull.id, "parent": null, "place": { "$ne": null }, "resolved": false,
        };
        let open = state.db.pull_comments().count_documents(open).await?;
        checks.push(Check {
            label: "All code comments resolved".into(),
            ok: open == 0,
        });
    }
    Ok(checks)
}

async fn detail(state: &AppState, repo: &Repo, pull: &Pull) -> ApiResult<Json<PullDetail>> {
    let source = branch(state, repo, &pull.source).await?;
    let target = branch(state, repo, &pull.target).await?;
    let is_open = pull.status == PullStatus::Open;
    let conflicts = match &target {
        Some(target) if is_open => state
            .git
            .merge_tree(repo.id, target, &pull.head)
            .await?
            .err()
            .unwrap_or_default(),
        _ => vec![],
    };
    Ok(Json(PullDetail {
        summary: pull.into(),
        description: pull.description.clone(),
        head: pull.head.clone(),
        checks: if is_open {
            checks(state, repo, pull).await?
        } else {
            vec![]
        },
        conflicts,
        source_exists: source.is_some(),
        target_exists: target.is_some(),
    }))
}

pub async fn show(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, number)): PullAddress,
) -> ApiResult<Json<PullDetail>> {
    let (_, repo) = open(&state, &user, &(org, key, name), Role::Viewer).await?;
    let pull = find(&state, &repo, number).await?;
    detail(&state, &repo, &pull).await
}

// ---- Writing ----

/// People asked to review, keeping the votes of those who were asked before.
async fn reviewers(
    state: &AppState,
    project: &Project,
    author: ObjectId,
    ids: &[String],
    before: &[Reviewer],
) -> ApiResult<Vec<Reviewer>> {
    if ids.len() > MAX_REVIEWERS {
        return Err(bad(format!(
            "There can be at most {MAX_REVIEWERS} reviewers."
        )));
    }
    let org = state
        .db
        .orgs()
        .find_one(doc! { "_id": project.org_id })
        .await?
        .ok_or(MISSING)?;
    let mut chosen: Vec<Reviewer> = Vec::new();
    for id in ids {
        let user_id = object_id(id, "Reviewer")?;
        if user_id == author {
            return Err(bad("The author can't review their own pull request."));
        }
        if chosen.iter().any(|r| r.user_id == user_id) {
            continue;
        }
        let known = before.iter().find(|r| r.user_id == user_id);
        if known.is_none() && !can_open(&org, project, user_id) {
            return Err(bad("A reviewer must be able to open the project."));
        }
        chosen.push(known.cloned().unwrap_or(Reviewer {
            user_id,
            vote: None,
        }));
    }
    Ok(chosen)
}

/// The items out of `numbers` that exist.
async fn known_items(state: &AppState, project: &Project, numbers: &[i64]) -> ApiResult<Vec<i64>> {
    let filter = doc! { "project_id": project.id, "number": { "$in": numbers } };
    let found = state.db.items().distinct("number", filter).await?;
    let mut found: Vec<i64> = found.iter().filter_map(whole).collect();
    found.sort_unstable();
    found.truncate(MAX_ITEMS);
    Ok(found)
}

fn whole(value: &Bson) -> Option<i64> {
    value.as_i64().or_else(|| value.as_i32().map(i64::from))
}

pub async fn create(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path(address): Address,
    Body(input): Body<NewPull>,
) -> ApiResult<(StatusCode, Json<PullDetail>)> {
    let db = &state.db;
    let (project, repo) = open(&state, &user, &address, Role::Member).await?;
    let (source, target) = (input.source, input.target);
    if source == target {
        return Err(bad("Choose two different branches."));
    }
    let head = branch(&state, &repo, &source).await?.ok_or(NO_BRANCH)?;
    let into = branch(&state, &repo, &target).await?.ok_or(NO_BRANCH)?;
    if state.git.merge_base(repo.id, &into, &head).await?.is_none() {
        return Err(bad(
            "These branches have no history in common, so they can't be merged.",
        ));
    }
    if state.git.contains(repo.id, &into, &head).await? {
        return Err(bad(format!(
            "{target} already has everything that is in {source}."
        )));
    }
    refuse_twin(&state, &repo, &source, &target).await?;

    let title = text(&input.title, "Title", 1, 200)?;
    let description = text(&input.description, "Description", 0, 20_000)?;
    let mut items = input.items;
    // "WEB-12" also counts in small letters in a branch, where that is the custom.
    let branch_name = source.to_uppercase().replace(['/', '_'], " ");
    items.extend(mentioned_items(
        &format!("{title}\n{description}\n{branch_name}"),
        &project.key,
    ));
    let items = known_items(&state, &project, &items).await?;
    let reviewers = reviewers(&state, &project, user.id, &input.reviewers, &[]).await?;
    let now = DateTime::now();
    let pull = Pull {
        id: ObjectId::new(),
        project_id: project.id,
        repo_id: repo.id,
        repo: repo.name.clone(),
        // Last of all, so that nothing refused uses up a number.
        number: db.next_pull(repo.id).await?,
        title,
        description,
        source,
        target,
        status: PullStatus::Open,
        draft: input.draft,
        author_id: user.id,
        author_name: user.name.clone(),
        reviewers,
        items,
        comment_count: 0,
        head,
        base: None,
        merge_sha: None,
        closed_by: None,
        closed_at: None,
        created_at: now,
        updated_at: now,
    };
    state.git.keep(repo.id, pull.number, &pull.head).await?;
    let named = mentioned(db, &input.mentions, &pull.description).await?;
    let people = (named.iter().map(|id| (*id, Reason::Mentioned)))
        .chain(pull.reviewers.iter().map(|r| (r.user_id, Reason::Review)));
    let mut ops = tell(db, &project, &about(&repo, &pull), &user, people, None).await?;
    ops.push(Op::Insert(PULLS, to_document(&pull)?));
    ops.push(live::code_changed(project.id));
    db.write_all(&ops).await?;
    // It exists by now, so trouble with its pipeline must not make it look refused.
    if let Err(error) = runs::after_pull(&state, &project, &repo, &user, &pull).await {
        tracing::error!(?error, "could not start a pipeline for a pull request");
    }
    state.work.notify_waiters();
    Ok((StatusCode::CREATED, detail(&state, &repo, &pull).await?))
}

/// Two open pull requests for the same branches would only confuse.
async fn refuse_twin(state: &AppState, repo: &Repo, source: &str, target: &str) -> ApiResult<()> {
    let twin = doc! { "repo_id": repo.id, "status": "open", "source": source, "target": target };
    match state.db.pulls().find_one(twin).await? {
        Some(twin) => Err(ApiError::Conflict(format!(
            "Pull request {} already asks for the same merge.",
            twin.number
        ))),
        None => Ok(()),
    }
}

pub async fn update(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, number)): PullAddress,
    Body(input): Body<PullPatch>,
) -> ApiResult<Json<PullDetail>> {
    let db = &state.db;
    let (project, repo) = open(&state, &user, &(org, key, name), Role::Member).await?;
    let old = find(&state, &repo, number).await?;
    let mut pull = old.clone();
    let mut set = Document::new();
    let mut people = Vec::new();
    if let Some(title) = input.title {
        pull.title = text(&title, "Title", 1, 200)?;
        set.insert("title", &pull.title);
    }
    if let Some(description) = input.description {
        pull.description = text(&description, "Description", 0, 20_000)?;
        set.insert("description", &pull.description);
        let before = mentioned(db, &input.mentions, &old.description).await?;
        let named = mentioned(db, &input.mentions, &pull.description).await?;
        let new = named.into_iter().filter(|id| !before.contains(id));
        people.extend(new.map(|id| (id, Reason::Mentioned)));
    }
    if let Some(draft) = input.draft {
        pull.draft = draft;
        set.insert("draft", draft);
    }
    if let Some(ids) = input.reviewers {
        pull.reviewers = reviewers(&state, &project, pull.author_id, &ids, &old.reviewers).await?;
        set.insert("reviewers", to_bson(&pull.reviewers)?);
        let known = |r: &&Reviewer| !old.reviewers.iter().any(|o| o.user_id == r.user_id);
        people.extend(
            pull.reviewers
                .iter()
                .filter(known)
                .map(|r| (r.user_id, Reason::Review)),
        );
    }
    if let Some(items) = input.items {
        pull.items = known_items(&state, &project, &items).await?;
        set.insert("items", &pull.items);
    }
    match input.status {
        Some(PullStatus::Closed) if old.status == PullStatus::Open => {
            // Keeps showing what it was about, whatever happens to the branches.
            pull.base = ends(&state, &repo, &old).await?.0;
            pull.status = PullStatus::Closed;
            pull.closed_at = Some(DateTime::now());
            pull.closed_by = Some(user.name.clone());
            people.extend(everyone(&old).map(|id| (id, Reason::Closed)));
        }
        Some(PullStatus::Open) if old.status == PullStatus::Closed => {
            pull.head = branch(&state, &repo, &pull.source)
                .await?
                .ok_or(NO_BRANCH)?;
            branch(&state, &repo, &pull.target)
                .await?
                .ok_or(NO_BRANCH)?;
            refuse_twin(&state, &repo, &pull.source, &pull.target).await?;
            state.git.keep(repo.id, pull.number, &pull.head).await?;
            pull.base = None;
            pull.status = PullStatus::Open;
            pull.closed_at = None;
            pull.closed_by = None;
        }
        Some(status) if status != old.status => {
            return Err(bad("A pull request can't be changed to that."));
        }
        _ => {}
    }
    if pull.status != old.status {
        for field in ["base", "status", "closed_at", "closed_by", "head"] {
            set.insert(
                field,
                to_document(&pull)?.remove(field).unwrap_or(Bson::Null),
            );
        }
    }
    if !set.is_empty() {
        pull.updated_at = DateTime::now();
        set.insert("updated_at", pull.updated_at);
        let mut ops = tell(db, &project, &about(&repo, &pull), &user, people, None).await?;
        let same = doc! { "_id": pull.id, "status": to_bson(&old.status)? };
        ops.push(Op::UpdateOne(PULLS, same, doc! { "$set": set }));
        ops.push(live::code_changed(project.id));
        db.write_all(&ops).await?;
    }
    detail(&state, &repo, &pull).await
}

fn everyone(pull: &Pull) -> impl Iterator<Item = ObjectId> {
    std::iter::once(pull.author_id).chain(pull.reviewers.iter().map(|r| r.user_id))
}

fn must_be_open(pull: &Pull) -> ApiResult<()> {
    if pull.status == PullStatus::Open {
        return Ok(());
    }
    Err(ApiError::Conflict(
        "This pull request is not open any more.".into(),
    ))
}

#[derive(Deserialize)]
pub struct Voting {
    /// Nothing takes a vote back.
    vote: Option<Vote>,
}

pub async fn vote(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, number)): PullAddress,
    Body(input): Body<Voting>,
) -> ApiResult<Json<PullDetail>> {
    let db = &state.db;
    let (project, repo) = open(&state, &user, &(org, key, name), Role::Member).await?;
    let mut pull = find(&state, &repo, number).await?;
    must_be_open(&pull)?;
    if pull.author_id == user.id {
        return Err(bad("You can't review your own pull request."));
    }
    let before = to_bson(&pull.reviewers)?;
    match pull.reviewers.iter_mut().find(|r| r.user_id == user.id) {
        Some(reviewer) => reviewer.vote = input.vote,
        None => pull.reviewers.push(Reviewer {
            user_id: user.id,
            vote: input.vote,
        }),
    }
    let reason = input.vote.map(|vote| match vote {
        Vote::Approved => Reason::Approved,
        Vote::Waiting => Reason::Waiting,
    });
    let people = reason.map(|reason| (pull.author_id, reason));
    let mut ops = tell(db, &project, &about(&repo, &pull), &user, people, None).await?;
    // Only if nobody else voted, and nothing was pushed, in the meantime.
    let same = doc! {
        "_id": pull.id, "status": "open", "head": &pull.head, "reviewers": before,
    };
    let set = doc! { "reviewers": to_bson(&pull.reviewers)?, "updated_at": DateTime::now() };
    ops.push(Op::UpdateOne(PULLS, same, doc! { "$set": set }));
    ops.push(live::code_changed(project.id));
    db.write_all(&ops).await?;
    detail(&state, &repo, &pull).await
}

// ---- Merging ----

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    /// Keeps every commit and adds one that joins the two branches.
    Merge,
    /// Turns everything into a single commit.
    Squash,
}

#[derive(Deserialize)]
pub struct Merging {
    /// The newest commit the person has seen, so that nothing unseen gets merged.
    head: String,
    way: Way,
    #[serde(default)]
    delete_source: bool,
    /// Moves linked items to a finished state where the workflow allows it.
    #[serde(default)]
    finish_items: bool,
}

pub async fn merge(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, number)): PullAddress,
    Body(input): Body<Merging>,
) -> ApiResult<Json<PullDetail>> {
    let (db, git) = (&state.db, &state.git);
    let (project, repo) = open(&state, &user, &(org, key, name), Role::Member).await?;
    let mut pull = find(&state, &repo, number).await?;
    must_be_open(&pull)?;
    if pull.draft {
        return Err(bad("This is still a draft. Mark it as ready first."));
    }
    if pull.head != input.head {
        let message = "New commits were pushed. Look at them before you merge.";
        return Err(ApiError::Conflict(message.into()));
    }
    if let Some(check) = checks(&state, &repo, &pull)
        .await?
        .iter()
        .find(|check| !check.ok)
    {
        return Err(bad(format!("Not ready to merge: {}.", check.label)));
    }
    let target = branch(&state, &repo, &pull.target)
        .await?
        .ok_or(NO_BRANCH)?;
    let base = git.merge_base(repo.id, &target, &pull.head).await?;
    let place = format!("refs/heads/{}", pull.target);
    let merged = if git.contains(repo.id, &target, &pull.head).await? {
        target.clone()
    } else {
        let tree = git
            .merge_tree(repo.id, &target, &pull.head)
            .await?
            .map_err(|files| {
                ApiError::Conflict(format!("Both branches changed {}.", files.join(", ")))
            })?;
        let (parents, first) = match input.way {
            Way::Merge => (
                vec![target.as_str(), pull.head.as_str()],
                format!("Merge pull request {number}: {}", pull.title),
            ),
            Way::Squash => (vec![target.as_str()], format!("{} (!{number})", pull.title)),
        };
        let items: Vec<_> = pull
            .items
            .iter()
            .map(|n| format!("{}-{n}", project.key))
            .collect();
        let parts = [first, pull.description.clone(), items.join(", ")];
        let message = parts
            .iter()
            .filter(|part| !part.is_empty())
            .cloned()
            .collect::<Vec<_>>();
        let message = message.join("\n\n");
        let author = (user.name.as_str(), user.email.as_str());
        let commit = git.commit_tree(repo.id, &tree, &parents, &message, author);
        let commit = commit.await?;
        if !git.set_ref(repo.id, &place, &commit, &target).await? {
            return Err(stale());
        }
        commit
    };

    pull.status = PullStatus::Merged;
    pull.base = base;
    pull.merge_sha = Some(merged.clone());
    pull.closed_at = Some(DateTime::now());
    pull.closed_by = Some(user.name.clone());
    pull.updated_at = DateTime::now();
    let people = everyone(&pull).map(|id| (id, Reason::Merged));
    let mut ops = tell(db, &project, &about(&repo, &pull), &user, people, None).await?;
    let set = doc! {
        "status": "merged",
        "base": &pull.base,
        "merge_sha": &merged,
        "closed_at": pull.closed_at,
        "closed_by": &pull.closed_by,
        "updated_at": pull.updated_at,
    };
    ops.push(Op::UpdateOne(
        PULLS,
        doc! { "_id": pull.id },
        doc! { "$set": set },
    ));
    ops.push(live::code_changed(project.id));
    db.write_all(&ops).await?;

    // From here on it is merged. What is left is tidying up, which must not make it look as
    // if it had failed.
    let mut updates = vec![Update {
        old: target,
        new: merged,
        name: place,
    }];
    if input.delete_source {
        let gone = Update {
            old: pull.head.clone(),
            new: code::NOTHING.into(),
            name: format!("refs/heads/{}", pull.source),
        };
        let allowed = code::refused(&state, &repo, std::slice::from_ref(&gone))
            .await?
            .is_empty();
        if allowed && git.delete_ref(repo.id, &gone.name, &gone.old).await? {
            updates.push(gone);
        }
    }
    if let Err(error) = code::pushed(&state, &repo, &user, &updates).await {
        tracing::error!(?error, "could not record a merge");
    }
    if input.finish_items {
        for number in &pull.items {
            if let Err(error) = items::finish(db, &project, &user, *number).await {
                tracing::info!(
                    ?error,
                    number,
                    "did not finish an item with its pull request"
                );
            }
        }
    }
    detail(&state, &repo, &pull).await
}

// ---- Comments ----

#[derive(Serialize)]
pub struct CommentView {
    id: String,
    parent: Option<String>,
    author_id: String,
    author_name: String,
    body: String,
    mentions: Vec<String>,
    place: Option<Place>,
    resolved: bool,
    created_at: String,
}

impl From<PullComment> for CommentView {
    fn from(c: PullComment) -> Self {
        Self {
            id: c.id.to_hex(),
            parent: c.parent.map(|id| id.to_hex()),
            author_id: c.author_id.to_hex(),
            author_name: c.author_name,
            body: c.body,
            mentions: c.mentions.iter().map(|id| id.to_hex()).collect(),
            place: c.place,
            resolved: c.resolved,
            created_at: iso(c.created_at),
        }
    }
}

#[derive(Deserialize)]
pub struct NewComment {
    body: String,
    #[serde(default)]
    mentions: Vec<String>,
    /// The comment it answers. Must be one that is not an answer itself.
    parent: Option<String>,
    /// The line of code it is about.
    place: Option<Place>,
}

#[derive(Deserialize)]
pub struct CommentPatch {
    resolved: bool,
}

pub async fn comments(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, number)): PullAddress,
) -> ApiResult<Json<Vec<CommentView>>> {
    let (_, repo) = open(&state, &user, &(org, key, name), Role::Viewer).await?;
    let pull = find(&state, &repo, number).await?;
    let rows: Vec<PullComment> = state
        .db
        .pull_comments()
        .find(doc! { "pull_id": pull.id })
        .sort(doc! { "_id": 1 })
        .limit(MAX_COMMENTS)
        .await?
        .try_collect()
        .await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

pub async fn add_comment(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, number)): PullAddress,
    Body(input): Body<NewComment>,
) -> ApiResult<(StatusCode, Json<CommentView>)> {
    let db = &state.db;
    let (project, repo) = open(&state, &user, &(org, key, name), Role::Member).await?;
    let pull = find(&state, &repo, number).await?;
    if pull.comment_count >= MAX_COMMENTS {
        return Err(bad(format!(
            "A pull request can have at most {MAX_COMMENTS} comments."
        )));
    }
    let parent = match &input.parent {
        Some(id) => {
            let filter = doc! {
                "_id": object_id(id, "Comment")?, "pull_id": pull.id, "parent": null,
            };
            let parent = db.pull_comments().find_one(filter).await?;
            Some(parent.ok_or(ApiError::NotFound("The comment you answer is gone."))?)
        }
        None => None,
    };
    if let Some(place) = &input.place {
        let fine = place.path.len() <= 1000 && place.text.len() <= 2000 && place.line > 0;
        if !fine || parent.is_some() {
            return Err(bad("A comment can't be placed there."));
        }
    }
    let body = text(&input.body, "Comment", 1, 10_000)?;
    let comment = PullComment {
        id: ObjectId::new(),
        project_id: project.id,
        repo_id: repo.id,
        pull_id: pull.id,
        parent: parent.as_ref().map(|parent| parent.id),
        author_id: user.id,
        author_name: user.name.clone(),
        mentions: mentioned(db, &input.mentions, &body).await?,
        body,
        place: input.place,
        resolved: false,
        created_at: DateTime::now(),
    };
    let talking = db
        .pull_comments()
        .distinct("author_id", doc! { "pull_id": pull.id })
        .await?;
    let people = (comment.mentions.iter().map(|id| (*id, Reason::Mentioned)))
        .chain(everyone(&pull).map(|id| (id, Reason::Commented)))
        .chain(
            talking
                .iter()
                .filter_map(Bson::as_object_id)
                .map(|id| (id, Reason::Commented)),
        );
    let subject = about(&repo, &pull);
    let mut ops = tell(db, &project, &subject, &user, people, Some(&comment.body)).await?;
    ops.push(Op::Insert(PULL_COMMENTS, to_document(&comment)?));
    let count = doc! { "$inc": { "comment_count": 1 }, "$set": { "updated_at": DateTime::now() } };
    ops.push(Op::UpdateOne(PULLS, doc! { "_id": pull.id }, count));
    // An answer to something that was settled opens it again.
    if let Some(parent) = parent.filter(|parent| parent.resolved) {
        let open = doc! { "$set": { "resolved": false } };
        ops.push(Op::UpdateMany(
            PULL_COMMENTS,
            doc! { "_id": parent.id },
            open,
        ));
    }
    ops.push(live::code_changed(project.id));
    db.write_all(&ops).await?;
    Ok((StatusCode::CREATED, Json(comment.into())))
}

type CommentAddress = Path<(String, String, String, i64, String)>;

async fn comment(state: &AppState, pull: &Pull, id: &str) -> ApiResult<PullComment> {
    let filter = doc! { "_id": object_id(id, "Comment")?, "pull_id": pull.id };
    let found = state.db.pull_comments().find_one(filter).await?;
    found.ok_or(ApiError::NotFound("Comment not found."))
}

/// Marks a discussion about a line of code as settled, or opens it again.
pub async fn resolve(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, number, id)): CommentAddress,
    Body(input): Body<CommentPatch>,
) -> ApiResult<StatusCode> {
    let (project, repo) = open(&state, &user, &(org, key, name), Role::Member).await?;
    let pull = find(&state, &repo, number).await?;
    let comment = comment(&state, &pull, &id).await?;
    if comment.place.is_none() {
        return Err(bad("Only comments on code can be resolved."));
    }
    let set = doc! { "$set": { "resolved": input.resolved } };
    state
        .db
        .write_all(&[
            Op::UpdateOne(PULL_COMMENTS, doc! { "_id": comment.id }, set),
            live::code_changed(project.id),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_comment(
    State(state): State<AppState>,
    CurrentUser(user): CurrentUser,
    Path((org, key, name, number, id)): CommentAddress,
) -> ApiResult<StatusCode> {
    let access = project_access(&state.db, &user, &org, &key, Role::Member).await?;
    let (project, repo) = open(&state, &user, &(org, key, name), Role::Member).await?;
    let pull = find(&state, &repo, number).await?;
    let comment = comment(&state, &pull, &id).await?;
    if comment.author_id != user.id && access.role_of(&user) != Some(Role::Admin) {
        return Err(ApiError::Forbidden(
            "Only its author or an admin can delete a comment.",
        ));
    }
    let answers = doc! { "parent": comment.id };
    if state.db.pull_comments().find_one(answers).await?.is_some() {
        return Err(bad(
            "Others have answered this comment, so it can't be deleted.",
        ));
    }
    let count = doc! { "$inc": { "comment_count": -1 } };
    state
        .db
        .write_all(&[
            Op::DeleteOne(PULL_COMMENTS, doc! { "_id": comment.id }),
            Op::UpdateOne(PULLS, doc! { "_id": pull.id }, count),
            live::code_changed(project.id),
        ])
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Records what a push means for open pull requests: new commits to review, or that a pull
/// request was merged by hand.
pub async fn after_push(
    state: &AppState,
    repo: &Repo,
    user: &User,
    update: &Update,
    branch: &str,
) -> ApiResult<Vec<Op>> {
    let mut ops = Vec::new();
    let sides = doc! { "$or": [{ "source": branch }, { "target": branch }] };
    let mut filter = doc! { "repo_id": repo.id, "status": "open" };
    filter.extend(sides);
    let pulls: Vec<Pull> = state.db.pulls().find(filter).await?.try_collect().await?;
    for pull in pulls {
        let mut set = Document::new();
        if pull.source == branch {
            state.git.keep(repo.id, pull.number, &update.new).await?;
            set.insert("head", &update.new);
            if rule_for(repo, &pull.target).is_some_and(|rule| rule.reset_on_push) {
                let fresh = pull.reviewers.iter().cloned();
                let fresh: Vec<_> = fresh.map(|r| Reviewer { vote: None, ..r }).collect();
                set.insert("reviewers", to_bson(&fresh)?);
            }
        } else if state.git.contains(repo.id, &update.new, &pull.head).await? {
            let base = match update.old.as_str() {
                code::NOTHING => None,
                old => state.git.merge_base(repo.id, old, &pull.head).await?,
            };
            set.extend(doc! {
                "status": "merged",
                "base": base,
                "merge_sha": &update.new,
                "closed_at": DateTime::now(),
                "closed_by": &user.name,
            });
        }
        if !set.is_empty() {
            set.insert("updated_at", DateTime::now());
            let still_open = doc! { "_id": pull.id, "status": "open" };
            ops.push(Op::UpdateMany(PULLS, still_open, doc! { "$set": set }));
        }
    }
    Ok(ops)
}
