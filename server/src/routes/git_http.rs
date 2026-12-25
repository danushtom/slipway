//! The addresses Git itself talks to when someone clones, fetches or pushes.

use std::{process::Stdio, time::Duration};

use axum::{
    Router,
    body::{Body as RawBody, Bytes},
    extract::State,
    http::{
        HeaderMap, StatusCode,
        header::{AUTHORIZATION, CONTENT_TYPE, WWW_AUTHENTICATE},
    },
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::{StreamExt, stream::BoxStream};
use mongodb::bson::doc;
use serde::Deserialize;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};
use tokio_util::io::ReaderStream;
use tower_http::decompression::RequestDecompressionLayer;

use super::{Path, Query, runner::JOB_PREFIX};
use crate::{
    AppState,
    auth::{digest, project_for, user_for_token},
    code,
    error::{ApiError, ApiResult, bad},
    git::MAX_PUSH,
    models::{Repo, Role, User},
};

/// Most that the list of branches at the start of a push may take up.
const MAX_COMMANDS: usize = 1024 * 1024;
/// How long the other side may be silent before a transfer is given up.
const IDLE: Duration = Duration::from_secs(60);

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/{org}/{key}/{repo}/info/refs", get(refs))
        .route("/{org}/{key}/{repo}/git-upload-pack", post(fetch))
        .route("/{org}/{key}/{repo}/git-receive-pack", post(push))
        // Git compresses larger requests.
        .layer(RequestDecompressionLayer::new())
}

#[derive(Deserialize)]
pub struct Service {
    service: Option<String>,
}

type Address = Path<(String, String, String)>;

/// Asks Git for a name and password, which makes it look them up or ask the person.
fn ask() -> Response {
    let header = (
        WWW_AUTHENTICATE,
        "Basic realm=\"Slipway\", charset=\"UTF-8\"",
    );
    let help = "Sign in with an access token as the password. Make one in your profile.\n";
    (StatusCode::UNAUTHORIZED, [header], help).into_response()
}

fn explain(error: ApiError) -> Response {
    match error {
        ApiError::Unauthorized(_) => ask(),
        other => other.into_response(),
    }
}

/// The token from a name and password. The name does not matter.
fn password(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, value) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = String::from_utf8(base64_decode(value.trim())?).ok()?;
    decoded
        .split_once(':')
        .map(|(_, password)| password.to_owned())
}

fn base64_decode(value: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode(value).ok()
}

async fn open(
    state: &AppState,
    headers: &HeaderMap,
    (org, key, name): &(String, String, String),
    writing: bool,
) -> ApiResult<(User, Repo)> {
    let token = password(headers).ok_or(ApiError::Unauthorized("Please sign in."))?;
    let user = user_for_token(state, &token, writing).await?;
    let needed = if writing { Role::Member } else { Role::Viewer };
    let project = project_for(&state.db, &user, org, key, needed).await?;
    let name = name.strip_suffix(".git").unwrap_or(name).to_lowercase();
    let repo = state
        .db
        .repos()
        .find_one(doc! { "project_id": project.id, "name": name })
        .await?
        .ok_or(ApiError::NotFound("Repository not found."))?;
    Ok((user, repo))
}

/// The repository to read from. A runner gets there with the password of the job it is doing,
/// and only to the repository that job is about.
async fn open_to_read(
    state: &AppState,
    headers: &HeaderMap,
    address: &(String, String, String),
) -> ApiResult<Repo> {
    let token = password(headers).filter(|token| token.starts_with(JOB_PREFIX));
    let Some(token) = token else {
        return Ok(open(state, headers, address, false).await?.1);
    };
    const WRONG: ApiError = ApiError::Unauthorized("This job is over.");
    let running = doc! { "token": digest(&token), "status": "running" };
    let job = state.db.jobs().find_one(running).await?.ok_or(WRONG)?;
    let run = state
        .db
        .runs()
        .find_one(doc! { "_id": job.run_id })
        .await?
        .ok_or(WRONG)?;
    let repo = state
        .db
        .repos()
        .find_one(doc! { "_id": run.repo_id })
        .await?
        .ok_or(WRONG)?;
    let name = address.2.strip_suffix(".git").unwrap_or(&address.2);
    if repo.name != name.to_lowercase() {
        return Err(ApiError::NotFound("Repository not found."));
    }
    Ok(repo)
}

/// One piece of text the way Git frames it: its length in four digits, then itself.
fn frame(data: &[u8]) -> Vec<u8> {
    let mut framed = format!("{:04x}", data.len() + 4).into_bytes();
    framed.extend(data);
    framed
}

fn protocol(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get("git-protocol")?.to_str().ok()?;
    let fine = |c: char| c.is_ascii_alphanumeric() || "=:.-_".contains(c);
    (value.len() <= 100 && value.chars().all(fine)).then_some(value)
}

async fn refs(
    State(state): State<AppState>,
    Path(address): Address,
    Query(query): Query<Service>,
    headers: HeaderMap,
) -> Response {
    let answer = async {
        let service = match query.service.as_deref() {
            Some("git-upload-pack") => "upload-pack",
            Some("git-receive-pack") => "receive-pack",
            _ => return Err(bad("Use Git to open this address.")),
        };
        let repo = match service {
            "receive-pack" => open(&state, &headers, &address, true).await?.1,
            _ => open_to_read(&state, &headers, &address).await?,
        };
        let mut command = state.git.command(repo.id);
        if let Some(protocol) = protocol(&headers) {
            command.env("GIT_PROTOCOL", protocol);
        }
        let output = command
            .args([service, "--stateless-rpc", "--advertise-refs"])
            .arg(state.git.path(repo.id))
            .output()
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        if !output.status.success() {
            return Err(ApiError::Internal("git could not list the branches".into()));
        }
        let mut body = frame(format!("# service=git-{service}\n").as_bytes());
        body.extend(b"0000");
        body.extend(output.stdout);
        let kind = format!("application/x-git-{service}-advertisement");
        Ok(([(CONTENT_TYPE, kind)], body).into_response())
    };
    answer.await.unwrap_or_else(explain)
}

async fn fetch(
    State(state): State<AppState>,
    Path(address): Address,
    headers: HeaderMap,
    body: RawBody,
) -> Response {
    let answer = async {
        let repo = open_to_read(&state, &headers, &address).await?;
        let turn = state.git.transfer().await?;
        let mut command = state.git.command(repo.id);
        if let Some(protocol) = protocol(&headers) {
            command.env("GIT_PROTOCOL", protocol);
        }
        let mut child = command
            .args(["upload-pack", "--stateless-rpc"])
            .arg(state.git.path(repo.id))
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or(ApiError::Internal("git: no output".into()))?;
        let mut stdin = stdin.ok_or(ApiError::Internal("git: no input".into()))?;
        tokio::spawn(async move {
            let mut chunks = body.into_data_stream();
            while let Ok(Some(Ok(chunk))) = timeout(IDLE, chunks.next()).await {
                if stdin.write_all(&chunk).await.is_err() {
                    break;
                }
            }
        });
        let (sender, receiver) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            // Letting go of these stops Git, and lets the next clone begin.
            let _held = (child, turn);
            let mut chunks = ReaderStream::with_capacity(stdout, 64 * 1024);
            while let Some(chunk) = chunks.next().await {
                // Ends when whoever is cloning hangs up or stops reading.
                if !matches!(timeout(IDLE, sender.send(chunk)).await, Ok(Ok(()))) {
                    break;
                }
            }
        });
        let stream = futures_util::stream::unfold(receiver, |mut receiver| async {
            receiver.recv().await.map(|chunk| (chunk, receiver))
        });
        let kind = [(CONTENT_TYPE, "application/x-git-upload-pack-result")];
        Ok((kind, RawBody::from_stream(stream)).into_response())
    };
    answer.await.unwrap_or_else(explain)
}

/// A branch or tag that a push wants to create, move or delete.
#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub old: String,
    pub new: String,
    pub name: String,
}

struct Request {
    updates: Vec<Update>,
    /// Whether answers go through a channel shared with progress messages.
    side_band: bool,
}

/// Reads the updates at the start of a push. `None` while more of it has to arrive.
fn parse_updates(data: &[u8]) -> ApiResult<Option<Request>> {
    let broken = || bad("That is not a push Git would send.");
    let mut request = Request {
        updates: vec![],
        side_band: false,
    };
    let mut at = 0;
    loop {
        let Some(length) = data.get(at..at + 4) else {
            return Ok(None);
        };
        let length = std::str::from_utf8(length).map_err(|_| broken())?;
        let length = usize::from_str_radix(length, 16).map_err(|_| broken())?;
        if length == 0 {
            return Ok(Some(request));
        }
        if length < 4 {
            return Err(broken());
        }
        let Some(line) = data.get(at + 4..at + length) else {
            return Ok(None);
        };
        at += length;
        let mut parts = line.splitn(2, |b| *b == 0);
        let command = parts.next().unwrap_or_default();
        if let Some(abilities) = parts.next() {
            request.side_band = String::from_utf8_lossy(abilities).contains("side-band-64k");
        }
        let command = std::str::from_utf8(command)
            .map_err(|_| broken())?
            .trim_end();
        // Says what the sender does not have, which only Git needs to know.
        if command.starts_with("shallow ") {
            continue;
        }
        let mut words = command.splitn(3, ' ');
        let (Some(old), Some(new), Some(name)) = (words.next(), words.next(), words.next()) else {
            return Err(broken());
        };
        request.updates.push(Update {
            old: old.into(),
            new: new.into(),
            name: name.into(),
        });
    }
}

/// Tells Git that none of the updates were made, and why.
fn refusal(request: &Request, reasons: &[(String, String)]) -> Vec<u8> {
    let mut report = frame(b"unpack ok\n");
    for update in &request.updates {
        let reason = reasons.iter().find(|(name, _)| *name == update.name);
        let reason = reason.map_or("not done, because another update was refused", |(_, r)| r);
        report.extend(frame(format!("ng {} {reason}\n", update.name).as_bytes()));
    }
    report.extend(b"0000");
    if !request.side_band {
        return report;
    }
    let mut body = Vec::new();
    for piece in report.chunks(60_000) {
        body.extend(frame(&[&[1], piece].concat()));
    }
    body.extend(b"0000");
    body
}

async fn push(
    State(state): State<AppState>,
    Path(address): Address,
    headers: HeaderMap,
    body: RawBody,
) -> Response {
    let answer = async {
        let (user, repo) = open(&state, &headers, &address, true).await?;
        let _turn = state.git.transfer().await?;
        let mut chunks = body.into_data_stream().boxed();
        let mut start = Vec::new();
        let request = loop {
            if let Some(request) = parse_updates(&start)? {
                break request;
            }
            match timeout(IDLE, chunks.next()).await.ok().flatten() {
                Some(Ok(chunk)) if start.len() < MAX_COMMANDS => start.extend(&chunk),
                _ => return Err(bad("The push was interrupted.")),
            }
        };
        let kind = [(CONTENT_TYPE, "application/x-git-receive-pack-result")];

        let reasons = code::refused(&state, &repo, &request.updates).await?;
        if !reasons.is_empty() {
            // Git only reads the answer once it has sent everything.
            drain(&mut chunks).await;
            return Ok((kind, refusal(&request, &reasons)).into_response());
        }
        let (state, updates) = (state.clone(), request.updates);
        // A task of its own, so that a push that is being stored is also recorded, even when
        // whoever sent it hangs up.
        let work = tokio::spawn(async move {
            let report = receive(&state, &repo, start, chunks).await?;
            // The push itself has worked by now, so this must not make it look failed.
            if let Err(error) = code::pushed(&state, &repo, &user, &updates).await {
                tracing::error!(?error, "could not record a push");
            }
            Ok::<_, ApiError>(report)
        });
        let report = work
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))??;
        Ok((kind, report).into_response())
    };
    answer.await.unwrap_or_else(explain)
}

async fn drain(chunks: &mut BoxStream<'static, Result<Bytes, axum::Error>>) {
    let mut left = MAX_PUSH;
    while let Ok(Some(Ok(chunk))) = timeout(IDLE, chunks.next()).await {
        left = left.saturating_sub(chunk.len() as u64);
        if left == 0 {
            break;
        }
    }
}

async fn receive(
    state: &AppState,
    repo: &Repo,
    start: Vec<u8>,
    mut chunks: BoxStream<'static, Result<Bytes, axum::Error>>,
) -> ApiResult<Vec<u8>> {
    let internal = |e: std::io::Error| ApiError::Internal(format!("git: {e}"));
    let room = code::room(state, repo)
        .await?
        .and_then(|room| u64::try_from(room).ok());
    let largest = room.map_or(MAX_PUSH, |room| room.clamp(1, MAX_PUSH));
    let mut child = state
        .git
        .command(repo.id)
        .args(["-c", &format!("receive.maxInputSize={largest}")])
        .args(["receive-pack", "--stateless-rpc"])
        .arg(state.git.path(repo.id))
        .stdin(Stdio::piped())
        .spawn()
        .map_err(internal)?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or(ApiError::Internal("git: no input".into()))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or(ApiError::Internal("git: no output".into()))?;
    let write = async {
        let mut whole = stdin.write_all(&start).await.is_ok();
        while whole {
            // Git notices by itself when the end is missing, and then stores nothing.
            whole = match timeout(IDLE, chunks.next()).await {
                Ok(Some(Ok(chunk))) => stdin.write_all(&chunk).await.is_ok(),
                _ => false,
            };
        }
        drop(stdin);
    };
    let mut report = Vec::new();
    let ((), read) = tokio::join!(write, stdout.read_to_end(&mut report));
    read.map_err(internal)?;
    child.wait().await.map_err(internal)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushes_are_read_as_they_arrive() {
        let zero = "0".repeat(40);
        let one = "1".repeat(40);
        let first = format!("{zero} {one} refs/heads/main\0 report-status side-band-64k\n");
        let second = format!("{one} {zero} refs/heads/old");
        let mut data = frame(first.as_bytes());
        data.extend(frame(second.as_bytes()));
        data.extend(b"0000PACK...");
        for cut in [0, 3, 50, data.len() - 8] {
            assert!(parse_updates(&data[..cut]).unwrap().is_none(), "{cut}");
        }
        let request = parse_updates(&data).unwrap().unwrap();
        assert!(request.side_band);
        let names: Vec<_> = request.updates.iter().map(|u| u.name.as_str()).collect();
        assert_eq!(names, ["refs/heads/main", "refs/heads/old"]);
        assert_eq!(
            (&request.updates[0].old, &request.updates[0].new),
            (&zero, &one)
        );
        for wrong in ["zzzz", "0002", "0008oops0000"] {
            assert!(parse_updates(wrong.as_bytes()).is_err(), "{wrong}");
        }
    }
}
