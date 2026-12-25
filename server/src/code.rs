//! What happens around a push: whether it is allowed, and what it changes elsewhere.

use std::collections::BTreeMap;

use mongodb::bson::{doc, oid::ObjectId};

use crate::{
    AppState,
    db::{CODE_LINKS, ORGS, Op, REPOS},
    error::{ApiError, ApiResult},
    live,
    models::{BranchRule, Repo, User},
    routes::{git_http::Update, pulls::after_push},
    runs,
};

/// Stands for no commit, where a branch is made or deleted.
pub const NOTHING: &str = "0000000000000000000000000000000000000000";
/// Commits of one branch in a push that are searched for work items.
const MAX_COMMITS: usize = 200;
/// Mentions of work items that one push can add.
const MAX_LINKS: usize = 500;
/// Branches of one push that start a pipeline. Someone who pushes many at once is moving a
/// repository, not asking for each of them to be built.
const MAX_RUNS: usize = 5;

/// The rule that protects a branch. One for the branch itself goes before one for a folder.
pub fn rule_for<'a>(repo: &'a Repo, branch: &str) -> Option<&'a BranchRule> {
    let within = |rule: &&BranchRule| {
        rule.branch
            .strip_suffix('*')
            .is_some_and(|folder| branch.starts_with(folder))
    };
    let exact = repo.rules.iter().find(|rule| rule.branch == branch);
    exact.or_else(|| {
        repo.rules
            .iter()
            .filter(within)
            .max_by_key(|rule| rule.branch.len())
    })
}

/// Bytes the organisation can still store, or nothing when its plan has no limit.
pub async fn room(state: &AppState, repo: &Repo) -> ApiResult<Option<i64>> {
    let org = state
        .db
        .orgs()
        .find_one(doc! { "_id": repo.org_id })
        .await?;
    Ok(org.and_then(|org| org.plan.limits().storage.map(|max| max - org.storage_bytes)))
}

/// Updates that must not be made, each with the reason. Any one stops the whole push.
pub async fn refused(
    state: &AppState,
    repo: &Repo,
    updates: &[Update],
) -> ApiResult<Vec<(String, String)>> {
    let mut reasons = Vec::new();
    let full = room(state, repo).await?.is_some_and(|room| room <= 0);
    for update in updates {
        let deleting = update.new == NOTHING;
        let branch = update.name.strip_prefix("refs/heads/");
        // A protected branch that is not there yet may still be made.
        let protected =
            update.old != NOTHING && branch.is_some_and(|branch| rule_for(repo, branch).is_some());
        let reason =
            if !update.name.starts_with("refs/heads/") && !update.name.starts_with("refs/tags/") {
                Some("only branches and tags can be pushed".to_owned())
            } else if protected {
                Some("this branch is protected, so open a pull request instead".to_owned())
            } else if deleting && branch == Some(repo.default_branch.as_str()) {
                Some("the default branch can't be deleted".to_owned())
            } else if full && !deleting {
                Some("the storage of your organisation's plan is used up".to_owned())
            } else {
                None
            };
        reasons.extend(reason.map(|reason| (update.name.clone(), reason)));
    }
    Ok(reasons)
}

/// Records a push: the space it takes, and the work items its commits mention.
pub async fn pushed(
    state: &AppState,
    repo: &Repo,
    user: &User,
    updates: &[Update],
) -> ApiResult<()> {
    let git = &state.git;
    let mut made = Vec::new();
    for update in updates {
        if let Some(branch) = update.name.strip_prefix("refs/heads/")
            && update.new != NOTHING
            && git.resolve(repo.id, branch).await?.as_deref() == Some(update.new.as_str())
        {
            made.push(update);
        }
    }

    // The first branch pushed becomes the default one, whatever its name is.
    if let Some(first) = made.first()
        && git.resolve(repo.id, &repo.default_branch).await?.is_none()
    {
        let branch = first.name.trim_start_matches("refs/heads/");
        let head = ["symbolic-ref", "HEAD", first.name.as_str()];
        git.run(repo.id, &head, b"").await?;
        let set = doc! { "$set": { "default_branch": branch } };
        state
            .db
            .repos()
            .update_one(doc! { "_id": repo.id }, set)
            .await?;
    }

    let mut ops = vec![live::code_changed(repo.project_id)];
    for update in &made {
        let branch = update.name.trim_start_matches("refs/heads/");
        ops.extend(after_push(state, repo, user, update, branch).await?);
    }
    let project = state
        .db
        .projects()
        .find_one(doc! { "_id": repo.project_id })
        .await?;
    if let Some(project) = &project {
        // Branches pushed together mostly share their commits, so each is noted once.
        let mut links = BTreeMap::new();
        for update in &made {
            // Only commits that are new with this push.
            let old = format!("^{}", update.old);
            let mut range = vec![update.new.as_str()];
            if update.old != NOTHING {
                range.push(&old);
            }
            for commit in git.log(repo.id, &range, "", 0, MAX_COMMITS).await? {
                let message = format!("{}\n{}", commit.subject, commit.body);
                for number in mentioned_items(&message, &project.key) {
                    let id = format!("{}:{number}:{}", repo.id, commit.sha);
                    links.entry(id).or_insert_with(|| (number, commit.clone()));
                }
            }
            if links.len() >= MAX_LINKS {
                break;
            }
        }
        for (id, (number, commit)) in links.into_iter().take(MAX_LINKS) {
            ops.push(Op::DeleteMany(CODE_LINKS, doc! { "_id": &id }));
            ops.push(Op::Insert(
                CODE_LINKS,
                doc! {
                    "_id": id,
                    "project_id": project.id,
                    "number": number,
                    "repo_id": repo.id,
                    "repo": &repo.name,
                    "sha": commit.sha,
                    "title": commit.subject,
                    "author": commit.author_name,
                    "at": commit.at,
                    "pushed_by": user.id,
                },
            ));
        }
    }
    state.db.write_all(&ops).await?;
    measure(state, repo.id).await?;
    if let Some(project) = project {
        for update in made.iter().take(MAX_RUNS) {
            let branch = update.name.trim_start_matches("refs/heads/");
            runs::after_push(state, &project, repo, user, update, branch).await?;
        }
        state.work.notify_waiters();
    }
    Ok(())
}

/// Brings a repository's recorded size, and its organisation's, up to date.
pub async fn measure(state: &AppState, repo: ObjectId) -> ApiResult<()> {
    loop {
        let size = state.git.size(repo).await?;
        let Some(known) = state.db.repos().find_one(doc! { "_id": repo }).await? else {
            return Ok(());
        };
        if known.size == size {
            return Ok(());
        }
        let change = doc! { "$inc": { "storage_bytes": size - known.size } };
        let written = state
            .db
            .write_all(&[
                // The old size in the filter keeps two pushes from counting the same bytes.
                Op::UpdateOne(
                    REPOS,
                    doc! { "_id": repo, "size": known.size },
                    doc! { "$set": { "size": size } },
                ),
                Op::UpdateOne(ORGS, doc! { "_id": known.org_id }, change),
            ])
            .await;
        // Another push was counted in the meantime, so this one is counted on top of it.
        if !matches!(written, Err(ApiError::Conflict(_))) {
            return written;
        }
    }
}

/// Numbers of the work items a text mentions, such as 12 for "WEB-12".
pub fn mentioned_items(text: &str, key: &str) -> Vec<i64> {
    let mut found = Vec::new();
    let marker = format!("{key}-");
    for (at, _) in text.match_indices(&marker) {
        let before = text[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_') {
            continue;
        }
        let rest = &text[at + marker.len()..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let ends = !rest[digits..].starts_with(|c: char| c.is_alphanumeric());
        if ends && let Ok(number) = rest[..digits].parse::<i64>() {
            found.push(number);
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::mentioned_items;

    #[test]
    fn work_items_are_found_in_messages() {
        let text = "WEB-12: fix (WEB-3), WEB-12 again. Not MYWEB-4, WEB-5x, web-6 or WEB-";
        assert_eq!(mentioned_items(text, "WEB"), [3, 12]);
        assert_eq!(mentioned_items("Löst WEB-7", "WEB"), [7]);
    }
}
