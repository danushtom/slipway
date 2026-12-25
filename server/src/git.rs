//! Runs Git on the repositories kept in the data folder.
//!
//! Git gets a clean environment: no settings of the computer it runs on, no prompts, and no
//! hooks. Names that come from people are always looked up first, and only the commit ids
//! found that way are passed on.

use std::{collections::HashMap, path::PathBuf, process::Stdio, sync::Arc, time::Duration};

use mongodb::bson::oid::ObjectId;
use serde::Serialize;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::{OwnedSemaphorePermit, Semaphore},
    time::timeout,
};

use crate::error::{ApiError, ApiResult, bad};

/// Quick lookups that may run at once, and clones and pushes that may.
const LOOKUPS: usize = 16;
const TRANSFERS: usize = 8;
const PATIENCE: Duration = Duration::from_secs(20);
/// Most output that is read from one command.
const MAX_OUTPUT: usize = 4 * 1024 * 1024;
/// Largest push that is accepted.
pub const MAX_PUSH: u64 = 512 * 1024 * 1024;

pub struct Git {
    root: PathBuf,
    trash: PathBuf,
    lookups: Semaphore,
    transfers: Arc<Semaphore>,
}

pub struct Output {
    pub ok: bool,
    /// What the command ended with, if it ended by itself.
    pub code: Option<i32>,
    pub bytes: Vec<u8>,
    /// Whether there was more than could be read.
    pub cut: bool,
}

#[derive(Serialize)]
pub struct Branch {
    pub name: String,
    pub sha: String,
    pub updated_at: String,
    pub subject: String,
}

#[derive(Serialize)]
pub struct Entry {
    pub name: String,
    /// "folder", "file", "link" or "module".
    pub kind: &'static str,
    pub size: Option<u64>,
}

#[derive(Clone, Serialize)]
pub struct Commit {
    pub sha: String,
    pub parents: Vec<String>,
    pub author_name: String,
    pub author_email: String,
    pub at: String,
    pub subject: String,
    pub body: String,
}

#[derive(Serialize)]
pub struct FileDiff {
    pub path: String,
    /// Set when the file was renamed.
    pub old_path: Option<String>,
    /// "added", "deleted", "renamed" or "changed".
    pub status: &'static str,
    pub binary: bool,
    pub additions: usize,
    pub deletions: usize,
    pub hunks: Vec<Hunk>,
}

#[derive(Serialize)]
pub struct Hunk {
    pub old_start: usize,
    pub new_start: usize,
    /// Each starts with a space, a plus or a minus, as Git writes them.
    pub lines: Vec<String>,
}

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::Internal(format!("git: {e}"))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

impl Git {
    pub fn new(data_dir: &std::path::Path) -> std::io::Result<Self> {
        let (root, trash) = (data_dir.join("repos"), data_dir.join("trash"));
        std::fs::create_dir_all(&root)?;
        std::fs::create_dir_all(&trash)?;
        Ok(Self {
            // Absolute, so that it means the same wherever Git runs.
            root: std::path::absolute(root)?,
            trash,
            lookups: Semaphore::new(LOOKUPS),
            transfers: Arc::new(Semaphore::new(TRANSFERS)),
        })
    }

    pub fn path(&self, repo: ObjectId) -> PathBuf {
        self.root.join(format!("{}.git", repo.to_hex()))
    }

    pub fn command(&self, repo: ObjectId) -> Command {
        let mut command = Command::new("git");
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("LC_ALL", "C")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .args(["-c", "safe.directory=*", "-c", "core.quotePath=false"])
            // Kept for pull requests, whose branches may be gone. Not for others to see.
            .args(["-c", "transfer.hideRefs=refs/pulls"])
            // Refuses damaged and malicious objects, but not the harmless oddities that old
            // repositories are known to have.
            .args(["-c", "receive.fsckObjects=true"])
            .args(["-c", "receive.fsck.zeroPaddedFilemode=ignore"])
            .args(["-c", "receive.fsck.missingSpaceBeforeDate=ignore"])
            .args(["-c", "receive.fsck.badTimezone=ignore"])
            // A folder that is never there, so no hook can ever run.
            .args(["-c", "core.hooksPath=/dev/null/none"])
            .arg("--git-dir")
            .arg(self.path(repo))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        command
    }

    /// Waits for a turn to clone or push.
    pub async fn transfer(&self) -> ApiResult<OwnedSemaphorePermit> {
        self.transfers
            .clone()
            .acquire_owned()
            .await
            .map_err(internal)
    }

    pub async fn run(&self, repo: ObjectId, args: &[&str], input: &[u8]) -> ApiResult<Output> {
        let _turn = self.lookups.acquire().await.map_err(internal)?;
        let mut child = self
            .command(repo)
            .args(args)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(internal)?;
        let mut stdin = child.stdin.take().ok_or_else(|| internal("no input"))?;
        let mut stdout = child.stdout.take().ok_or_else(|| internal("no output"))?;
        let work = async {
            let write = async {
                // A command that does not read its input closes it early, which is fine.
                let _ = stdin.write_all(input).await;
                drop(stdin);
            };
            let read = async {
                let mut bytes = Vec::new();
                let limit = MAX_OUTPUT as u64 + 1;
                (&mut stdout)
                    .take(limit)
                    .read_to_end(&mut bytes)
                    .await
                    .map(|_| bytes)
            };
            let ((), bytes) = tokio::join!(write, read);
            let mut bytes = bytes.map_err(internal)?;
            let cut = bytes.len() > MAX_OUTPUT;
            if cut {
                bytes.truncate(MAX_OUTPUT);
                child.start_kill().map_err(internal)?;
            }
            let status = child.wait().await.map_err(internal)?;
            Ok(Output {
                ok: cut || status.success(),
                code: status.code(),
                bytes,
                cut,
            })
        };
        timeout(PATIENCE, work)
            .await
            .map_err(|_| internal("took too long"))?
    }

    /// Output of a command, or nothing when Git says it cannot be done.
    async fn read(&self, repo: ObjectId, args: &[&str]) -> ApiResult<Option<Output>> {
        Ok(Some(self.run(repo, args, b"").await?).filter(|output| output.ok))
    }

    /// Output of a command that has to work, as one trimmed line.
    async fn line(&self, repo: ObjectId, args: &[&str], input: &[u8]) -> ApiResult<String> {
        let output = self.run(repo, args, input).await?;
        if !output.ok {
            return Err(internal(format!("{} failed", args.first().unwrap_or(&""))));
        }
        Ok(text(&output.bytes).trim().to_owned())
    }

    pub async fn create(&self, repo: ObjectId, branch: &str) -> ApiResult<()> {
        let head = format!("--initial-branch={branch}");
        self.line(repo, &["init", "--bare", "--quiet", &head], b"")
            .await?;
        Ok(())
    }

    /// Deletes a repository's files. What cannot be deleted now is found by `sweep`.
    pub async fn delete(&self, repo: ObjectId) {
        if let Err(error) = tokio::fs::remove_dir_all(self.path(repo)).await
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(%error, "could not delete a repository's files yet");
        }
    }

    /// Puts aside the files of a repository that has no record. They are only deleted a month
    /// later, as the record may be missing because an older backup was restored.
    pub async fn put_aside(&self, repo: ObjectId) -> std::io::Result<()> {
        let now = chrono::Utc::now().timestamp();
        let place = self.trash.join(format!("{now}-{}.git", repo.to_hex()));
        tokio::fs::rename(self.path(repo), place).await
    }

    /// Deletes what was put aside long ago.
    pub async fn empty_trash(&self) -> std::io::Result<()> {
        let before = chrono::Utc::now().timestamp() - 30 * 24 * 60 * 60;
        let mut folder = tokio::fs::read_dir(&self.trash).await?;
        while let Some(entry) = folder.next_entry().await? {
            let name = entry.file_name();
            let since = name
                .to_str()
                .and_then(|name| name.split_once('-')?.0.parse::<i64>().ok());
            if since.is_some_and(|since| since < before) {
                tokio::fs::remove_dir_all(entry.path()).await?;
            }
        }
        Ok(())
    }

    /// Ids of all repositories that have files.
    pub async fn stored(&self) -> std::io::Result<Vec<ObjectId>> {
        let mut found = Vec::new();
        let mut folder = tokio::fs::read_dir(&self.root).await?;
        while let Some(entry) = folder.next_entry().await? {
            let name = entry.file_name();
            let id = name.to_str().and_then(|name| name.strip_suffix(".git"));
            found.extend(id.and_then(|id| id.parse::<ObjectId>().ok()));
        }
        Ok(found)
    }

    /// Bytes a repository's history takes up.
    pub async fn size(&self, repo: ObjectId) -> ApiResult<i64> {
        let folder = self.path(repo).join("objects");
        // Git has a command for this too, but it leaves out small files on Windows.
        tokio::task::spawn_blocking(move || folder_size(&folder))
            .await
            .map_err(internal)
    }

    /// Commit id behind a branch, a tag or a full commit id.
    pub async fn resolve(&self, repo: ObjectId, name: &str) -> ApiResult<Option<String>> {
        if !is_ref_name(name) {
            return Ok(None);
        }
        let mut candidates = vec![format!("refs/heads/{name}"), format!("refs/tags/{name}")];
        if is_sha(name) {
            candidates.push(name.to_owned());
        }
        for candidate in candidates {
            let commit = format!("{candidate}^{{commit}}");
            let args = [
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &commit,
            ];
            if let Some(output) = self.read(repo, &args).await? {
                return Ok(Some(text(&output.bytes).trim().to_owned()));
            }
        }
        Ok(None)
    }

    /// The commit a branch is at.
    pub async fn branch(&self, repo: ObjectId, name: &str) -> ApiResult<Option<String>> {
        if !is_ref_name(name) {
            return Ok(None);
        }
        let name = format!("refs/heads/{name}");
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &name,
        ];
        Ok(self
            .read(repo, &args)
            .await?
            .map(|output| text(&output.bytes).trim().to_owned()))
    }

    /// Where the histories of two commits meet.
    pub async fn merge_base(&self, repo: ObjectId, a: &str, b: &str) -> ApiResult<Option<String>> {
        let found = self.read(repo, &["merge-base", a, b]).await?;
        Ok(found.map(|output| text(&output.bytes).trim().to_owned()))
    }

    /// Whether one commit has another in its history.
    pub async fn contains(&self, repo: ObjectId, whole: &str, part: &str) -> ApiResult<bool> {
        Ok(self
            .run(repo, &["merge-base", "--is-ancestor", part, whole], b"")
            .await?
            .ok)
    }

    /// Merges two commits without storing the result anywhere but as files. Returns the id of
    /// the merged files, or the names of those that do not fit together.
    pub async fn merge_tree(
        &self,
        repo: ObjectId,
        ours: &str,
        theirs: &str,
    ) -> ApiResult<Result<String, Vec<String>>> {
        let args = [
            "merge-tree",
            "--write-tree",
            "-z",
            "--name-only",
            "--no-messages",
            ours,
            theirs,
        ];
        let output = self.run(repo, &args, b"").await?;
        let mut parts = output
            .bytes
            .split(|b| *b == 0)
            .filter(|part| !part.is_empty())
            .map(text);
        match (output.code, parts.next()) {
            (Some(0), Some(tree)) => Ok(Ok(tree.trim().to_owned())),
            (Some(1), Some(_)) => Ok(Err(parts.collect())),
            // Git says no more than that it cannot do it, as for unrelated histories.
            _ => Ok(Err(vec!["everything (the branches are unrelated)".into()])),
        }
    }

    /// Points a branch at another commit, provided it still is where it was.
    pub async fn set_ref(
        &self,
        repo: ObjectId,
        name: &str,
        new: &str,
        old: &str,
    ) -> ApiResult<bool> {
        Ok(self
            .run(repo, &["update-ref", name, new, old], b"")
            .await?
            .ok)
    }

    pub async fn delete_ref(&self, repo: ObjectId, name: &str, old: &str) -> ApiResult<bool> {
        Ok(self
            .run(repo, &["update-ref", "-d", name, old], b"")
            .await?
            .ok)
    }

    /// Keeps the commits of a pull request, whatever happens to its branch.
    pub async fn keep(&self, repo: ObjectId, pull: i64, sha: &str) -> ApiResult<()> {
        let name = format!("refs/pulls/{pull}");
        self.line(repo, &["update-ref", &name, sha], b"")
            .await
            .map(drop)
    }

    /// How many commits each branch has that the given one lacks, and the other way round.
    pub async fn distances(
        &self,
        repo: ObjectId,
        from: &str,
    ) -> ApiResult<HashMap<String, (u32, u32)>> {
        let format = format!("--format=%(refname:strip=2)%00%(ahead-behind:{from})");
        let args = [
            "for-each-ref",
            "--count=500",
            "--sort=-creatordate",
            &format,
            "refs/heads",
        ];
        let Some(output) = self.read(repo, &args).await? else {
            return Ok(HashMap::new());
        };
        let distance = |line: &str| {
            let (name, counts) = line.split_once('\0')?;
            let (ahead, behind) = counts.split_once(' ')?;
            Some((name.to_owned(), (ahead.parse().ok()?, behind.parse().ok()?)))
        };
        Ok(text(&output.bytes).lines().filter_map(distance).collect())
    }

    /// Branches or tags, the most recently changed first.
    pub async fn refs(&self, repo: ObjectId, kind: &str) -> ApiResult<Vec<Branch>> {
        let args = [
            "for-each-ref",
            "--count=500",
            "--sort=-creatordate",
            "--format=%(refname:strip=2)%00%(objectname)%00%(creatordate:iso-strict)%00%(contents:subject)",
            kind,
        ];
        let Some(output) = self.read(repo, &args).await? else {
            return Ok(vec![]);
        };
        let branch = |line: &str| {
            let mut parts = line.splitn(4, '\0').map(str::to_owned);
            Some(Branch {
                name: parts.next()?,
                sha: parts.next()?,
                updated_at: parts.next()?,
                subject: parts.next()?,
            })
        };
        Ok(text(&output.bytes).lines().filter_map(branch).collect())
    }

    /// What is in a folder, folders first. `None` when there is no such folder.
    pub async fn tree(
        &self,
        repo: ObjectId,
        sha: &str,
        path: &str,
    ) -> ApiResult<Option<Vec<Entry>>> {
        let folder = format!("{sha}:{path}");
        let args = ["ls-tree", "-z", "--long", "--end-of-options", &folder];
        let Some(output) = self.read(repo, &args).await? else {
            return Ok(None);
        };
        let entry = |line: &[u8]| {
            let line = text(line);
            let (about, name) = line.split_once('\t')?;
            let mut about = about.split_ascii_whitespace();
            let (mode, kind) = (about.next()?, about.next()?);
            Some(Entry {
                name: name.to_owned(),
                kind: match (mode, kind) {
                    (_, "tree") => "folder",
                    (_, "commit") => "module",
                    ("120000", _) => "link",
                    _ => "file",
                },
                size: about.nth(1).and_then(|size| size.parse().ok()),
            })
        };
        let mut entries: Vec<Entry> = output.bytes.split(|b| *b == 0).filter_map(entry).collect();
        entries.sort_by_key(|e| (e.kind != "folder", e.name.to_lowercase()));
        Ok(Some(entries))
    }

    /// A file and its size, or `None` when there is no such file. Larger files come back cut.
    pub async fn file(
        &self,
        repo: ObjectId,
        sha: &str,
        path: &str,
    ) -> ApiResult<Option<(u64, Output)>> {
        let object = format!("{sha}:{path}");
        let input = format!("{object}\n");
        let about = self
            .run(repo, &["cat-file", "--batch-check"], input.as_bytes())
            .await?;
        let about = text(&about.bytes);
        let mut about = about.split_ascii_whitespace();
        let (Some(id), Some("blob"), Some(size)) = (about.next(), about.next(), about.next())
        else {
            return Ok(None);
        };
        let contents = self.read(repo, &["cat-file", "blob", id]).await?;
        Ok(contents.map(|contents| (size.parse().unwrap_or(0), contents)))
    }

    /// Commits leading up to one, newest first, as `git log` picks them.
    pub async fn log(
        &self,
        repo: ObjectId,
        range: &[&str],
        path: &str,
        skip: usize,
        count: usize,
    ) -> ApiResult<Vec<Commit>> {
        let (skip, count) = (format!("--skip={skip}"), format!("--max-count={count}"));
        let format = "--format=%H%x00%P%x00%an%x00%ae%x00%aI%x00%s%x00%b%x1e";
        let mut args = vec!["log", "--no-color", format, &skip, &count];
        args.extend(range);
        args.push("--");
        // Taken as it is written, not as a pattern.
        let literal = format!(":(literal){path}");
        if !path.is_empty() {
            args.push(&literal);
        }
        let Some(output) = self.read(repo, &args).await? else {
            return Ok(vec![]);
        };
        let commit = |record: &str| {
            let mut parts = record
                .trim_start_matches('\n')
                .splitn(7, '\0')
                .map(str::to_owned);
            Some(Commit {
                sha: parts.next().filter(|sha| !sha.is_empty())?,
                parents: parts
                    .next()?
                    .split_ascii_whitespace()
                    .map(str::to_owned)
                    .collect(),
                author_name: parts.next()?,
                author_email: parts.next()?,
                at: parts.next()?,
                subject: parts.next()?,
                body: parts.next()?.trim().to_owned(),
            })
        };
        Ok(text(&output.bytes)
            .split('\u{1e}')
            .filter_map(commit)
            .collect())
    }

    /// What changed between two commits, or in one commit when `from` is its parent or, for
    /// the first commit, nothing. Also says whether it was too much to show in full.
    pub async fn diff(
        &self,
        repo: ObjectId,
        from: Option<&str>,
        to: &str,
    ) -> ApiResult<(Vec<FileDiff>, bool)> {
        let empty;
        let from = match from {
            Some(from) => from,
            None => {
                empty = self
                    .line(repo, &["hash-object", "-t", "tree", "--stdin"], b"")
                    .await?;
                &empty
            }
        };
        let args = [
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--unified=3",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--end-of-options",
            from,
            to,
            "--",
        ];
        let Some(output) = self.read(repo, &args).await? else {
            return Err(internal("diff failed"));
        };
        Ok((parse_diff(&text(&output.bytes)), output.cut))
    }

    /// Stores files as a new commit on a branch that does not exist yet.
    pub async fn first_commit(
        &self,
        repo: ObjectId,
        branch: &str,
        files: &[(&str, &str)],
        author: (&str, &str),
    ) -> ApiResult<()> {
        let mut tree = String::new();
        for (name, contents) in files {
            let args = ["hash-object", "-w", "--stdin"];
            let id = self.line(repo, &args, contents.as_bytes()).await?;
            tree.push_str(&format!("100644 blob {id}\t{name}\n"));
        }
        let tree = self.line(repo, &["mktree"], tree.as_bytes()).await?;
        let sha = self
            .commit_tree(repo, &tree, &[], "First commit", author)
            .await?;
        let branch = format!("refs/heads/{branch}");
        self.line(repo, &["update-ref", &branch, &sha, ""], b"")
            .await
            .map(drop)
    }

    pub async fn commit_tree(
        &self,
        repo: ObjectId,
        tree: &str,
        parents: &[&str],
        message: &str,
        (name, email): (&str, &str),
    ) -> ApiResult<String> {
        // Git refuses names made only of characters it leaves out.
        let clean = |value: &str| value.replace(['<', '>', '\n', '\0'], "").trim().to_owned();
        let name = Some(clean(name))
            .filter(|n| !n.is_empty())
            .unwrap_or("Someone".into());
        let (name, email) = (
            format!("user.name={name}"),
            format!("user.email={}", clean(email)),
        );
        let mut args = vec!["-c", name.as_str(), "-c", email.as_str(), "commit-tree"];
        for parent in parents {
            args.extend(["-p", parent]);
        }
        args.extend(["-F", "-", tree]);
        self.line(repo, &args, message.as_bytes()).await
    }
}

/// Files that disappear while they are being counted, because Git tidies up, count as nothing.
fn folder_size(folder: &std::path::Path) -> i64 {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| match entry.metadata() {
            Ok(about) if about.is_dir() => folder_size(&entry.path()),
            Ok(about) => about.len() as i64,
            Err(_) => 0,
        })
        .sum()
}

pub fn is_sha(name: &str) -> bool {
    name.len() == 40 && name.chars().all(|c| c.is_ascii_hexdigit())
}

/// Whether Git would accept this as the name of a branch or tag.
pub fn is_ref_name(name: &str) -> bool {
    let forbidden = |c: char| c.is_control() || " ~^:?*[\\".contains(c);
    !name.is_empty()
        && name.len() <= 200
        && name != "@"
        && !name.contains(forbidden)
        && !name.contains("..")
        && !name.contains("@{")
        && !name.ends_with('.')
        && name.split('/').all(|part| {
            !part.is_empty() && !part.starts_with(['.', '-']) && !part.ends_with(".lock")
        })
}

/// A path inside a repository, without anything that could lead elsewhere.
pub fn clean_path(path: &str) -> ApiResult<String> {
    let path = path.trim_matches('/');
    let fine = path.is_empty()
        || (path.len() <= 1000
            && !path.contains(['\0', '\n'])
            && path.split('/').all(|part| !matches!(part, "" | "." | "..")));
    if fine {
        Ok(path.to_owned())
    } else {
        Err(bad("That path is not valid."))
    }
}

/// Reads the output of `git diff`.
pub fn parse_diff(text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    // Lines of the current hunk that are still to come, on the old and the new side.
    let (mut old_left, mut new_left) = (0_usize, 0_usize);
    for line in text.split('\n') {
        if (old_left, new_left) != (0, 0)
            && let Some(file) = files.last_mut()
            && let Some(hunk) = file.hunks.last_mut()
        {
            match line.as_bytes().first() {
                Some(b'+') => {
                    new_left = new_left.saturating_sub(1);
                    file.additions += 1;
                }
                Some(b'-') => {
                    old_left = old_left.saturating_sub(1);
                    file.deletions += 1;
                }
                // Says that the file has no line break at its end.
                Some(b'\\') => continue,
                _ => {
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                }
            }
            hunk.lines.push(line.to_owned());
            continue;
        }
        if let Some(names) = line.strip_prefix("diff --git ") {
            // Both names are the same unless a later line says otherwise.
            let half = names.len() / 2;
            let path = names
                .get(half + 1..)
                .and_then(|name| name.strip_prefix("b/"));
            files.push(FileDiff {
                path: path.unwrap_or(names).to_owned(),
                old_path: None,
                status: "changed",
                binary: false,
                additions: 0,
                deletions: 0,
                hunks: vec![],
            });
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if line.starts_with("new file mode") {
            file.status = "added";
        } else if line.starts_with("deleted file mode") {
            file.status = "deleted";
        } else if let Some(from) = line.strip_prefix("rename from ") {
            file.status = "renamed";
            file.old_path = Some(from.to_owned());
        } else if let Some(to) = line.strip_prefix("rename to ") {
            file.path = to.to_owned();
        } else if line.starts_with("Binary files ") {
            file.binary = true;
        } else if let Some(ranges) = line.strip_prefix("@@ -") {
            let mut ranges = ranges.split(' ');
            let range = |value: Option<&str>| -> (usize, usize) {
                let value = value.unwrap_or("").trim_start_matches('+');
                let (start, count) = value.split_once(',').unwrap_or((value, "1"));
                (start.parse().unwrap_or(0), count.parse().unwrap_or(0))
            };
            let (old, new) = (range(ranges.next()), range(ranges.next()));
            (old_left, new_left) = (old.1, new.1);
            file.hunks.push(Hunk {
                old_start: old.0,
                new_start: new.0,
                lines: vec![],
            });
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_git_could_misread_are_refused() {
        for name in ["main", "feature/WEB-12", "v1.0", "a_b-c"] {
            assert!(is_ref_name(name), "{name}");
        }
        for name in [
            "",
            "-x",
            "--upload-pack=evil",
            "a..b",
            "a b",
            "a~1",
            "a^",
            "HEAD@{1}",
            "a:b",
            "/a",
            "a/",
            "a//b",
            ".hidden",
            "a/.b",
            "a.lock",
            "a.",
            "a\nb",
            "@",
            "a*",
        ] {
            assert!(!is_ref_name(name), "{name}");
        }
        assert_eq!(
            clean_path("/src/main.rs/").ok().as_deref(),
            Some("src/main.rs")
        );
        for path in ["../etc", "a/../b", "a//b", "./a", "a\0b"] {
            assert!(clean_path(path).is_err(), "{path}");
        }
    }

    #[test]
    fn diffs_are_read_line_by_line() {
        let text = "diff --git a/a.txt b/a.txt\nindex 1..2 100644\n--- a/a.txt\n+++ b/a.txt\n\
            @@ -1,3 +1,3 @@ fn x\n one\n--- two\n+++ three\n four\n\
            diff --git a/old b/new\nsimilarity index 90%\nrename from old\nrename to new\n\
            diff --git a/p.png b/p.png\nnew file mode 100644\nBinary files /dev/null and b/p.png differ\n";
        let files = parse_diff(text);
        assert_eq!(files.len(), 3);
        // Lines that look like headers are still lines of the file.
        assert_eq!(
            files[0].hunks[0].lines,
            [" one", "--- two", "+++ three", " four"]
        );
        assert_eq!((files[0].additions, files[0].deletions), (1, 1));
        assert_eq!(
            (files[1].status, files[1].path.as_str()),
            ("renamed", "new")
        );
        assert_eq!(files[1].old_path.as_deref(), Some("old"));
        assert_eq!((files[2].status, files[2].binary), ("added", true));
    }
}
