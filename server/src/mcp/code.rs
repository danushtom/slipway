//! Tools for repositories, pull requests and pipelines.

use axum::http::Method;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Reply,
    context::{Answer, Context, Trouble, part},
    names::{Place, Project},
};

/// Characters of code or of a log in one answer.
const MAX_TEXT: usize = 80_000;

/// Finds a repository. Without a name it is the only one there is.
async fn repo_at(context: &Context, place: &Place, repo: Option<&str>) -> Answer<String> {
    let repos: Vec<Value> = context.get(&place.at("/repos")).await?;
    let names: Vec<&str> = repos
        .iter()
        .filter_map(|repo| repo["name"].as_str())
        .collect();
    let found = match repo {
        Some(wanted) => names
            .iter()
            .find(|name| name.eq_ignore_ascii_case(wanted.trim())),
        None if names.len() == 1 => names.first(),
        None => None,
    };
    match found {
        Some(name) => Ok(place.at(&format!("/repos/{}", part(name)))),
        None if names.is_empty() => Err("This project has no repositories.".into()),
        None => Err(Trouble(format!(
            "Say which repository: {}.",
            names.join(", ")
        ))),
    }
}

fn cut(mut text: String, hint: &str) -> String {
    if text.len() > MAX_TEXT {
        let mut end = MAX_TEXT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str(&format!("\n\n[There is more. {hint}]"));
    }
    text
}

fn short(commit: &Value) -> Value {
    json!({ "sha": commit["sha"], "at": commit["at"], "by": commit["author_name"], "subject": commit["subject"] })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListCode {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of a repository, for its branches and tags.
    repo: Option<String>,
    /// Lists commits instead of branches.
    #[serde(default)]
    commits: bool,
    /// Branch, tag or commit whose commits to list. The default branch if left out.
    version: Option<String>,
    /// Only commits that changed this file or folder.
    path: Option<String>,
    /// "next" from the answer before.
    after: Option<String>,
}

pub async fn list_code(context: &Context, args: ListCode) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    if args.repo.is_none() && !args.commits {
        let repos: Vec<Value> = context.get(&place.at("/repos")).await?;
        let repos = repos.iter().map(|repo| {
            let name = repo["name"].as_str().unwrap_or_default();
            json!({
                "name": name,
                "description": repo["description"],
                "default_branch": repo["default_branch"],
                "git": format!("{}/git/{}/{}/{name}.git", context.base_url, place.org, place.key),
                "url": place.link(context, &format!("code/{name}")),
            })
        });
        let repos: Vec<Value> = repos.collect();
        return Ok(json!({ "repositories": repos }).into());
    }
    let repo = repo_at(context, &place, args.repo.as_deref()).await?;
    if args.commits {
        let mut path = format!(
            "{repo}/commits?path={}",
            part(args.path.as_deref().unwrap_or_default())
        );
        for (name, value) in [("version", &args.version), ("after", &args.after)] {
            if let Some(value) = value {
                path.push_str(&format!("&{name}={}", part(value)));
            }
        }
        let page: Value = context.get(&path).await?;
        let commits = page["items"].as_array().into_iter().flatten().map(short);
        let commits: Vec<Value> = commits.collect();
        return Ok(json!({ "commits": commits, "next": page["next"] }).into());
    }
    let versions: Value = context.get(&format!("{repo}/versions")).await?;
    let list = |name: &str| {
        let list = versions[name].as_array().into_iter().flatten().take(100).map(|branch| {
            json!({
                "name": branch["name"], "sha": branch["sha"], "updated": branch["updated_at"], "subject": branch["subject"],
                "ahead": branch["ahead"], "behind": branch["behind"], "protected": branch["protected"].as_bool().filter(|is| *is),
            })
        });
        list.collect::<Vec<_>>()
    };
    Ok(json!({ "branches": list("branches"), "tags": list("tags") }).into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadCode {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the repository, if there are several.
    repo: Option<String>,
    /// The file or folder, such as "src/main.ts". The top folder if left out.
    path: Option<String>,
    /// Branch, tag or commit. The default branch if left out.
    version: Option<String>,
    /// First line to read of a file, starting at 1.
    from_line: Option<usize>,
    /// How many lines to read, up to 2000. 800 if left out.
    lines: Option<usize>,
}

pub async fn read_code(context: &Context, args: ReadCode) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let repo = repo_at(context, &place, args.repo.as_deref()).await?;
    let path = args.path.as_deref().unwrap_or_default().trim_matches('/');
    let mut at = format!("path={}", part(path));
    if let Some(version) = &args.version {
        at.push_str(&format!("&version={}", part(version)));
    }
    if !path.is_empty()
        && let Ok(file) = context.get::<Value>(&format!("{repo}/file?{at}")).await
    {
        let Some(text) = file["text"].as_str() else {
            return Ok(Reply::text(format!(
                "{path} has {} bytes and is not a text that can be read here.",
                file["size"]
            )));
        };
        let from = args.from_line.unwrap_or(1).max(1);
        let count = args.lines.unwrap_or(800).clamp(1, 2000);
        let total = text.lines().count();
        let some: Vec<&str> = text.lines().skip(from - 1).take(count).collect();
        let last = (from - 1 + some.len()).min(total);
        let head = format!("{path}, lines {from} to {last} of {total}\n\n");
        return Ok(Reply::text(cut(
            head + &some.join("\n"),
            "Read fewer lines at a time.",
        )));
    }
    let folder: Value = context.get(&format!("{repo}/tree?{at}")).await?;
    let entries = folder["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| {
            let name = entry["name"].as_str().unwrap_or_default();
            match entry["kind"].as_str() {
                Some("folder") => format!("{name}/"),
                _ => match entry["size"].as_u64() {
                    Some(size) => format!("{name} ({size} bytes)"),
                    None => name.to_owned(),
                },
            }
        });
    let entries: Vec<String> = entries.collect();
    Ok(json!({ "folder": if path.is_empty() { "/" } else { path }, "entries": entries, "last_commit": short(&folder["last_commit"]) }).into())
}

/// Changes the way Git shows them.
fn diff(files: &[Value], only: Option<&str>) -> Answer<String> {
    let word = |file: &Value, name: &str| file[name].as_str().unwrap_or_default().to_owned();
    let mut text = String::new();
    let fits =
        |file: &&Value| only.is_none_or(|only| file["path"] == only || file["old_path"] == only);
    let mut found = false;
    for file in files.iter().filter(fits) {
        found = true;
        let old = file["old_path"]
            .as_str()
            .map(|old| format!(", was {old}"))
            .unwrap_or_default();
        text.push_str(&format!(
            "=== {} ({}{old}, +{} -{})\n",
            word(file, "path"),
            word(file, "status"),
            file["additions"],
            file["deletions"],
        ));
        if file["binary"] == true {
            text.push_str("Not a text.\n");
        }
        for hunk in file["hunks"].as_array().into_iter().flatten() {
            text.push_str(&format!(
                "@@ -{} +{} @@\n",
                hunk["old_start"], hunk["new_start"]
            ));
            for line in hunk["lines"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    if !found {
        let names: Vec<String> = files.iter().map(|file| word(file, "path")).collect();
        return Err(Trouble(match names.is_empty() {
            true => "Nothing is different.".into(),
            false => format!("That file did not change. These did: {}.", names.join(", ")),
        }));
    }
    Ok(text)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadChanges {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the repository, if there are several.
    repo: Option<String>,
    /// Number of a pull request.
    pull_request: Option<i64>,
    /// A commit.
    commit: Option<String>,
    /// With target: the branch, tag or commit that has the changes.
    source: Option<String>,
    /// With source: the one to compare it with.
    target: Option<String>,
    /// Only the changes to this file.
    file: Option<String>,
}

pub async fn read_changes(context: &Context, args: ReadChanges) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let repo = repo_at(context, &place, args.repo.as_deref()).await?;
    let (head, changes): (String, Value) =
        match (args.pull_request, &args.commit, &args.source, &args.target) {
            (Some(number), None, None, None) => (
                String::new(),
                context.get(&format!("{repo}/pulls/{number}/files")).await?,
            ),
            (None, Some(sha), None, None) => {
                let commit: Value = context
                    .get(&format!("{repo}/commits/{}", part(sha)))
                    .await?;
                let word = |name: &str| commit[name].as_str().unwrap_or_default();
                let head = format!(
                    "{} by {}, {}\n{}\n{}\n\n",
                    word("sha"),
                    word("author_name"),
                    word("at"),
                    word("subject"),
                    word("body")
                );
                (head, commit)
            }
            (None, None, Some(source), Some(target)) => {
                let path = format!(
                    "{repo}/compare?source={}&target={}",
                    part(source),
                    part(target)
                );
                let changes: Value = context.get(&path).await?;
                let commits = changes["commits"].as_array().into_iter().flatten();
                let commits = commits.map(|c| {
                    format!(
                        "{} {}\n",
                        c["sha"].as_str().unwrap_or_default(),
                        c["subject"].as_str().unwrap_or_default()
                    )
                });
                (
                    format!("Commits:\n{}\n", commits.collect::<String>()),
                    changes,
                )
            }
            _ => {
                return Err(
                    "Give one of these: pull_request, commit, or source and target.".into(),
                );
            }
        };
    let files = changes["files"].as_array().cloned().unwrap_or_default();
    let mut text = head + &diff(&files, args.file.as_deref())?;
    if changes["cut"] == true {
        text.push_str("\n[Slipway shows only part of changes this large.]\n");
    }
    Ok(Reply::text(cut(
        text,
        "Ask for one file at a time with file.",
    )))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveBranch {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the repository, if there are several.
    repo: Option<String>,
    /// Name of the new branch. With the key of an item in it, such as "WEB-12-login", the
    /// commits on it are linked to that item.
    name: String,
    /// Branch, tag or commit to start from.
    from: String,
}

pub async fn save_branch(context: &Context, args: SaveBranch) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let repo = repo_at(context, &place, args.repo.as_deref()).await?;
    let body = json!({ "name": args.name, "from": args.from });
    context
        .send::<Value>(Method::POST, &format!("{repo}/branches"), &body)
        .await?;
    Ok(Reply::text(format!("Made the branch {}.", args.name)))
}

// ---- Pull requests ----

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Open,
    Merged,
    Closed,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListPulls {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the repository, if there are several.
    repo: Option<String>,
    /// All of them if left out.
    status: Option<Status>,
    /// "next" from the answer before.
    after: Option<String>,
}

fn show_pull(project: &Project, pull: &Value) -> Value {
    let reviewers = pull["reviewers"].as_array().into_iter().flatten();
    let reviewers =
        reviewers.map(|r| json!({ "name": project.person_name(&r["user_id"]), "vote": r["vote"] }));
    let items = pull["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64);
    json!({
        "number": pull["number"], "title": pull["title"], "status": pull["status"], "draft": pull["draft"].as_bool().filter(|is| *is),
        "source": pull["source"], "target": pull["target"], "by": pull["author_name"],
        "reviewers": reviewers.collect::<Vec<_>>(),
        "items": items.map(|n| project.key(n)).collect::<Vec<_>>(),
        "comments": pull["comment_count"], "created": pull["created_at"], "updated": pull["updated_at"],
        "closed": pull["closed_at"], "closed_by": pull["closed_by"], "merge_commit": pull["merge_sha"],
    })
}

pub async fn list_pull_requests(context: &Context, args: ListPulls) -> Answer<Reply> {
    let project = context
        .project(context.place(args.project.as_deref()).await?)
        .await?;
    let repo = repo_at(context, &project.place, args.repo.as_deref()).await?;
    let mut path = format!("{repo}/pulls?");
    if let Some(status) = args.status {
        path.push_str(&format!(
            "status={}&",
            json!(status).as_str().unwrap_or_default()
        ));
    }
    if let Some(after) = &args.after {
        path.push_str(&format!("after={}", part(after)));
    }
    let page: Value = context.get(path.trim_end_matches(['?', '&'])).await?;
    let pulls = page["items"].as_array().into_iter().flatten();
    let pulls: Vec<Value> = pulls.map(|pull| show_pull(&project, pull)).collect();
    Ok(json!({ "pull_requests": pulls, "next": page["next"] }).into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WhichPull {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the repository, if there are several.
    repo: Option<String>,
    number: i64,
}

pub async fn get_pull_request(context: &Context, args: WhichPull) -> Answer<Reply> {
    let project = context
        .project(context.place(args.project.as_deref()).await?)
        .await?;
    let repo = repo_at(context, &project.place, args.repo.as_deref()).await?;
    let at = format!("{repo}/pulls/{}", args.number);
    let pull: Value = context.get(&at).await?;
    let comments: Vec<Value> = context.get(&format!("{at}/comments")).await?;
    let mut answer = show_pull(&project, &pull);
    let checks = pull["checks"].as_array().into_iter().flatten();
    let left = checks
        .filter(|check| check["ok"] == false)
        .map(|check| check["label"].clone());
    answer["description"] = pull["description"].clone();
    // What merge_pull_request asks for.
    answer["head"] = pull["head"].clone();
    answer["not_ready_because"] = left.collect();
    answer["conflicts"] = pull["conflicts"].clone();
    let comment = |c: &Value| {
        let place = &c["place"];
        let line = place["path"]
            .as_str()
            .map(|path| format!("{path}:{}", place["line"]));
        json!({
            "id": c["id"], "answers": c["parent"], "by": c["author_name"], "at": c["created_at"], "text": c["body"],
            "line": line, "code": place["text"], "resolved": c["resolved"].as_bool().filter(|is| *is),
        })
    };
    answer["comments"] = comments.iter().map(comment).collect();
    Ok(answer.into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreatePull {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the repository, if there are several.
    repo: Option<String>,
    title: String,
    /// What it changes and why, in Markdown.
    #[serde(default)]
    description: String,
    /// The branch with the changes.
    source: String,
    /// The branch they go into.
    target: String,
    /// Names or email addresses of members who should look at it.
    #[serde(default)]
    reviewers: Vec<String>,
    /// Keys of the work items it is for.
    #[serde(default)]
    items: Vec<String>,
    /// Not ready to be merged yet.
    #[serde(default)]
    draft: bool,
}

fn ids(project: &Project, names: &[String]) -> Answer<Vec<String>> {
    names
        .iter()
        .map(|name| Ok(project.person(name)?.id.clone()))
        .collect()
}

fn numbers(project: &Project, keys: &[String]) -> Answer<Vec<i64>> {
    keys.iter().map(|key| project.number(key)).collect()
}

pub async fn create_pull_request(context: &Context, args: CreatePull) -> Answer<Reply> {
    let project = context
        .project(context.place(args.project.as_deref()).await?)
        .await?;
    let repo = repo_at(context, &project.place, args.repo.as_deref()).await?;
    let body = json!({
        "title": args.title, "description": args.description, "mentions": project.mentions(&args.description),
        "source": args.source, "target": args.target, "draft": args.draft,
        "reviewers": ids(&project, &args.reviewers)?, "items": numbers(&project, &args.items)?,
    });
    let pull: Value = context
        .send(Method::POST, &format!("{repo}/pulls"), &body)
        .await?;
    Ok(show_pull(&project, &pull).into())
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum OpenOrClosed {
    Open,
    Closed,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdatePull {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the repository, if there are several.
    repo: Option<String>,
    number: i64,
    title: Option<String>,
    description: Option<String>,
    /// All reviewers. They take the place of the ones it has.
    reviewers: Option<Vec<String>>,
    /// Keys of all work items it is for. They take the place of the ones it has.
    items: Option<Vec<String>>,
    draft: Option<bool>,
    /// "closed" gives up on it, "open" takes it up again.
    status: Option<OpenOrClosed>,
}

pub async fn update_pull_request(context: &Context, args: UpdatePull) -> Answer<Reply> {
    let project = context
        .project(context.place(args.project.as_deref()).await?)
        .await?;
    let repo = repo_at(context, &project.place, args.repo.as_deref()).await?;
    let mut body = json!({});
    if let Some(title) = &args.title {
        body["title"] = title.as_str().into();
    }
    if let Some(text) = &args.description {
        body["description"] = text.as_str().into();
        body["mentions"] = json!(project.mentions(text));
    }
    if let Some(names) = &args.reviewers {
        body["reviewers"] = ids(&project, names)?.into();
    }
    if let Some(keys) = &args.items {
        body["items"] = numbers(&project, keys)?.into();
    }
    if let Some(draft) = args.draft {
        body["draft"] = draft.into();
    }
    if let Some(status) = args.status {
        body["status"] = json!(status);
    }
    let pull: Value = context
        .send(
            Method::PATCH,
            &format!("{repo}/pulls/{}", args.number),
            &body,
        )
        .await?;
    Ok(show_pull(&project, &pull).into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommentPull {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the repository, if there are several.
    repo: Option<String>,
    number: i64,
    /// The comment, in Markdown.
    text: String,
    /// The changed file it is about.
    file: Option<String>,
    /// The line in the new version of that file.
    line: Option<usize>,
    /// The line is one of the old version, such as one that was taken out.
    #[serde(default)]
    old_version: bool,
    /// Id of the comment it answers, from get_pull_request.
    answers: Option<String>,
}

/// What a line of a changed file says.
fn line_of(files: &[Value], path: &str, line: usize, old: bool) -> Option<String> {
    let file = files.iter().find(|file| file["path"] == path)?;
    for hunk in file["hunks"].as_array()? {
        let start = |name: &str| hunk[name].as_u64().map(|n| n as usize);
        let (mut before, mut after) = (start("old_start")?, start("new_start")?);
        for text in hunk["lines"].as_array()?.iter().filter_map(Value::as_str) {
            let (is_old, is_new) = (!text.starts_with('+'), !text.starts_with('-'));
            if (old && is_old && before == line) || (!old && is_new && after == line) {
                return Some(text.get(1..).unwrap_or_default().to_owned());
            }
            before += usize::from(is_old);
            after += usize::from(is_new);
        }
    }
    None
}

pub async fn comment_on_pull_request(context: &Context, args: CommentPull) -> Answer<Reply> {
    let project = context
        .project(context.place(args.project.as_deref()).await?)
        .await?;
    let repo = repo_at(context, &project.place, args.repo.as_deref()).await?;
    let at = format!("{repo}/pulls/{}", args.number);
    let place = match (&args.file, args.line) {
        (Some(path), Some(line)) => {
            let changes: Value = context.get(&format!("{at}/files")).await?;
            let files = changes["files"].as_array().cloned().unwrap_or_default();
            let text = line_of(&files, path, line, args.old_version).ok_or_else(|| {
                Trouble(format!(
                    "Line {line} of {path} is not in the changes. read_changes shows which are."
                ))
            })?;
            json!({ "path": path, "old": args.old_version, "line": line, "text": text })
        }
        (None, None) => Value::Null,
        _ => return Err("A comment on a line needs both file and line.".into()),
    };
    let body = json!({ "body": args.text, "mentions": project.mentions(&args.text), "parent": args.answers, "place": place });
    let comment: Value = context
        .send(Method::POST, &format!("{at}/comments"), &body)
        .await?;
    Ok(json!({ "commented": true, "id": comment["id"] }).into())
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ballot {
    Approve,
    /// Something has to change first.
    NeedsChanges,
    TakeBack,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Review {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the repository, if there are several.
    repo: Option<String>,
    number: i64,
    vote: Ballot,
}

pub async fn review_pull_request(context: &Context, args: Review) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let repo = repo_at(context, &place, args.repo.as_deref()).await?;
    let vote = match args.vote {
        Ballot::Approve => json!("approved"),
        Ballot::NeedsChanges => json!("waiting"),
        Ballot::TakeBack => Value::Null,
    };
    let path = format!("{repo}/pulls/{}/vote", args.number);
    context
        .send::<Value>(Method::POST, &path, &json!({ "vote": vote }))
        .await?;
    Ok(Reply::text("Voted."))
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    /// Keeps every commit.
    Merge,
    /// Turns them into a single one.
    Squash,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Merge {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Name of the repository, if there are several.
    repo: Option<String>,
    number: i64,
    /// The head that get_pull_request gave, so that nothing unseen gets merged.
    head: String,
    way: Way,
    /// Deletes the source branch afterwards.
    #[serde(default)]
    delete_source: bool,
    /// Moves the linked work items to done.
    #[serde(default)]
    finish_items: bool,
}

pub async fn merge_pull_request(context: &Context, args: Merge) -> Answer<Reply> {
    let project = context
        .project(context.place(args.project.as_deref()).await?)
        .await?;
    let repo = repo_at(context, &project.place, args.repo.as_deref()).await?;
    let body = json!({ "head": args.head, "way": args.way, "delete_source": args.delete_source, "finish_items": args.finish_items });
    let path = format!("{repo}/pulls/{}/merge", args.number);
    context.send::<Value>(Method::POST, &path, &body).await?;
    let pull: Value = context
        .get(&format!("{repo}/pulls/{}", args.number))
        .await?;
    Ok(show_pull(&project, &pull).into())
}

// ---- Pipelines ----

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Progress {
    /// Waits for someone to let it go to its environment.
    Approval,
    Queued,
    Running,
    Passed,
    Failed,
    Canceled,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListRuns {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Number of one run, for its jobs and steps.
    run: Option<i64>,
    /// Only runs of this repository.
    repo: Option<String>,
    /// Only runs for this branch.
    branch: Option<String>,
    status: Option<Progress>,
    /// "next" from the answer before.
    after: Option<String>,
}

fn show_run(run: &Value) -> Value {
    json!({
        "number": run["number"], "pipeline": run["name"], "status": run["status"], "error": run["error"], "commit": run["title"], "sha": run["sha"],
        "repo": run["repo"], "branch": run["branch"], "set_off_by": run["trigger"], "pull_request": run["pull"], "started_by": run["started_by_name"],
        "created": run["created_at"], "finished": run["finished_at"],
    })
}

pub async fn list_runs(context: &Context, args: ListRuns) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    if let Some(number) = args.run {
        let run: Value = context.get(&place.at(&format!("/runs/{number}"))).await?;
        let mut answer = show_run(&run);
        let job = |job: &Value| {
            let steps = job["steps"].as_array().into_iter().flatten();
            let steps = steps.map(|s| json!({ "name": s["name"], "status": s["status"] }));
            json!({
                "name": job["key"], "status": job["status"], "error": job["error"], "needs": job["needs"], "environment": job["environment"],
                "approved_by": job["approved_by"], "you_can_approve": job["can_approve"].as_bool().filter(|can| *can), "runner": job["runner"],
                "started": job["started_at"], "finished": job["finished_at"], "steps": steps.collect::<Vec<_>>(),
            })
        };
        answer["jobs"] = run["jobs"]
            .as_array()
            .into_iter()
            .flatten()
            .map(job)
            .collect();
        let files = run["artifacts"].as_array().into_iter().flatten();
        answer["files"] = files
            .map(|f| json!({ "name": f["name"], "job": f["job"], "bytes": f["size"] }))
            .collect();
        return Ok(answer.into());
    }
    let mut path = place.at("/runs?");
    let status = args
        .status
        .map(|s| json!(s).as_str().unwrap_or_default().to_owned());
    for (name, value) in [
        ("repo", args.repo),
        ("branch", args.branch),
        ("status", status),
        ("after", args.after),
    ] {
        if let Some(value) = value {
            path.push_str(&format!("{name}={}&", part(&value)));
        }
    }
    let page: Value = context.get(path.trim_end_matches(['?', '&'])).await?;
    let runs: Vec<Value> = page["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(show_run)
        .collect();
    Ok(json!({ "runs": runs, "next": page["next"] }).into())
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadLog {
    /// Key of the project, if there are several.
    project: Option<String>,
    /// Number of the run.
    run: i64,
    /// Name of the job. The one that failed if left out, or else the last one.
    job: Option<String>,
    /// How many lines to read from the end, up to 2000. 200 if left out.
    lines: Option<usize>,
}

pub async fn read_log(context: &Context, args: ReadLog) -> Answer<Reply> {
    const MAX_PARTS: usize = 100;
    let place = context.place(args.project.as_deref()).await?;
    let run: Value = context
        .get(&place.at(&format!("/runs/{}", args.run)))
        .await?;
    let jobs = run["jobs"].as_array().cloned().unwrap_or_default();
    let name = |job: &Value| job["key"].as_str().unwrap_or_default().to_owned();
    let job = match &args.job {
        Some(wanted) => jobs
            .iter()
            .find(|job| name(job) == *wanted)
            .ok_or_else(|| {
                let names: Vec<String> = jobs.iter().map(name).collect();
                Trouble(format!(
                    "There is no job {wanted}. There is: {}.",
                    names.join(", ")
                ))
            })?,
        None => {
            let failed = jobs.iter().find(|job| job["status"] == "failed");
            let begun = jobs.iter().rfind(|job| !job["started_at"].is_null());
            failed
                .or(begun)
                .ok_or("No job of this run has begun yet.")?
        }
    };
    let log = place.at(&format!("/runs/{}/jobs/{}/log", args.run, part(&name(job))));
    let keep = args.lines.unwrap_or(200).clamp(1, 2000);
    let (mut text, mut step, mut after) = (String::new(), None, String::new());
    for _ in 0..MAX_PARTS {
        let page: Value = context.get(&format!("{log}{after}")).await?;
        for piece in page["items"].as_array().into_iter().flatten() {
            if step != piece["step"].as_u64() {
                step = piece["step"].as_u64();
                let title = step.and_then(|at| job["steps"][at as usize]["name"].as_str());
                text.push_str(&format!("\n=== {}\n", title.unwrap_or_default()));
            }
            text.push_str(piece["text"].as_str().unwrap_or_default());
        }
        // Only the end is wanted, so the start need not be kept.
        if text.len() > 4 * MAX_TEXT {
            let mut from = text.len() - 2 * MAX_TEXT;
            while !text.is_char_boundary(from) {
                from += 1;
            }
            text.drain(..from);
        }
        match page["next"].as_str() {
            Some(next) => after = format!("?after={}", part(next)),
            None => break,
        }
    }
    let lines: Vec<&str> = text.trim().lines().collect();
    let mut end = lines[lines.len().saturating_sub(keep)..].join("\n");
    if end.len() > MAX_TEXT {
        let mut from = end.len() - MAX_TEXT;
        while !end.is_char_boundary(from) {
            from += 1;
        }
        end.drain(..from);
    }
    let status = job["status"].as_str().unwrap_or_default();
    let error = job["error"]
        .as_str()
        .map(|error| format!(": {error}"))
        .unwrap_or_default();
    Ok(Reply::text(format!(
        "Job {} of run {}, {status}{error}\n\n{end}",
        name(job),
        args.run
    )))
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Starts the pipeline for a branch.
    Start,
    /// Does a run once more.
    Again,
    Stop,
    /// Lets a waiting job go to its environment.
    Approve,
    /// Keeps it from going there.
    Reject,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ControlRun {
    /// Key of the project, if there are several.
    project: Option<String>,
    action: Action,
    /// Number of the run. For everything but start.
    run: Option<i64>,
    /// Name of the waiting job. For approve and reject.
    job: Option<String>,
    /// Name of the repository. For start, when there are several.
    repo: Option<String>,
    /// For start. The default branch if left out.
    branch: Option<String>,
}

pub async fn control_run(context: &Context, args: ControlRun) -> Answer<Reply> {
    let place = context.place(args.project.as_deref()).await?;
    let number = || args.run.ok_or("Say which run, by its number.");
    let run: Value = match args.action {
        Action::Start => {
            let repo = repo_at(context, &place, args.repo.as_deref()).await?;
            let repo = repo.rsplit('/').next().unwrap_or_default();
            let body = json!({ "repo": repo, "branch": args.branch });
            context
                .send(Method::POST, &place.at("/runs"), &body)
                .await?
        }
        Action::Again => {
            let path = place.at(&format!("/runs/{}/again", number()?));
            context.send(Method::POST, &path, &json!({})).await?
        }
        Action::Stop => {
            let path = place.at(&format!("/runs/{}/stop", number()?));
            context
                .send::<Value>(Method::POST, &path, &json!({}))
                .await?;
            context
                .get(&place.at(&format!("/runs/{}", number()?)))
                .await?
        }
        Action::Approve | Action::Reject => {
            let job = args.job.as_deref().ok_or("Say which job, by its name.")?;
            let path = place.at(&format!("/runs/{}/jobs/{}/decision", number()?, part(job)));
            let body = json!({ "approve": matches!(args.action, Action::Approve) });
            context.send::<Value>(Method::POST, &path, &body).await?;
            context
                .get(&place.at(&format!("/runs/{}", number()?)))
                .await?
        }
    };
    Ok(show_run(&run).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_changes_are_found() {
        let files = [
            json!({ "path": "a.rs", "status": "changed", "additions": 1, "deletions": 1, "binary": false, "hunks": [
            { "old_start": 10, "new_start": 12, "lines": [" same", "-out", "+in", " end"] },
        ] }),
        ];
        let line = |line, old| line_of(&files, "a.rs", line, old);
        assert_eq!(line(12, false).as_deref(), Some("same"));
        assert_eq!(line(13, false).as_deref(), Some("in"));
        assert_eq!(line(11, true).as_deref(), Some("out"));
        assert_eq!(line(12, true).as_deref(), Some("end"));
        assert_eq!(line(99, false), None);
        assert!(
            diff(&files, None)
                .unwrap()
                .starts_with("=== a.rs (changed, +1 -1)\n@@ -10 +12 @@\n same\n-out")
        );
        assert!(diff(&files, Some("b.rs")).unwrap_err().0.contains("a.rs"));
    }
}
