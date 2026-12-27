//! Carries out one job from start to end.

use std::{path::Path, sync::Arc, time::Duration};

use serde_json::json;
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    sync::{mpsc, watch},
    time::{MissedTickBehavior, interval, timeout},
};

use crate::{
    Config, Failure,
    machine::{Machine, check_out, unpack},
    mask::Mask,
    server::{Job, Refused, Server},
};

/// How often what was written is sent on.
const BEAT: Duration = Duration::from_secs(1);
/// Beats without news after which the server hears that all is well.
const QUIET_BEATS: u32 = 10;
const LARGEST_REPORT: usize = 200 * 1024;
/// A line without an end is sent on once it is this long.
const LONGEST_LINE: usize = 64 * 1024;

enum News {
    Text(usize, String),
    Status(usize, &'static str),
}

/// Does the job and tells the server how it went. Returns the same in a few words.
pub async fn carry_out(
    config: &Config,
    server: &Arc<Server>,
    job: Job,
    mut stopping: watch::Receiver<bool>,
) -> String {
    let (news, incoming) = mpsc::channel(1024);
    let (lost, mut job_lost) = watch::channel(false);
    let reporter = tokio::spawn(report(server.clone(), job.id.clone(), incoming, lost));
    let limit = Duration::from_secs(job.timeout_minutes * 60);
    let (cancel, canceled) = watch::channel(false);
    let work = do_job(config, server, &job, news, canceled);
    tokio::pin!(work);
    let result = tokio::select! {
        result = &mut work => result.map_err(|e| e.to_string()),
        () = tokio::time::sleep(limit) => {
            cancel.send_replace(true);
            let _ = work.await;
            Err(format!("It took longer than {} minutes.", job.timeout_minutes))
        }
        _ = job_lost.changed() => {
            // Gives it the chance to end what it started.
            cancel.send_replace(true);
            let _ = work.await;
            return "stopped".into();
        }
        _ = stopping.changed() => {
            cancel.send_replace(true);
            let _ = work.await;
            Err("The runner was shut down.".into())
        }
    };
    // The last lines have to arrive before the end does.
    let _ = reporter.await;
    let error = result.err();
    for wait in [1, 5, 15, 30] {
        match server
            .finish(&job.id, error.as_deref(), error.is_none())
            .await
        {
            Ok(()) | Err(Refused::NotOurs) => break,
            Err(Refused::Other(problem)) => {
                eprintln!("{problem}");
                tokio::time::sleep(Duration::from_secs(wait)).await;
            }
        }
    }
    error.map_or_else(|| "passed".into(), |error| format!("failed: {error}"))
}

/// Collects news and sends it on once a second. Raises `lost` when the server no longer
/// wants the job done.
async fn report(
    server: Arc<Server>,
    job: String,
    mut incoming: mpsc::Receiver<News>,
    lost: watch::Sender<bool>,
) {
    let mut waiting: Vec<(usize, String, Option<&'static str>)> = Vec::new();
    let mut beat = interval(BEAT);
    beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let (mut open, mut quiet) = (true, 0);
    while open || !waiting.is_empty() {
        tokio::select! {
            news = incoming.recv(), if open => match news {
                None => open = false,
                Some(News::Status(step, status)) => {
                    waiting.push((step, String::new(), Some(status)));
                    continue;
                }
                Some(News::Text(step, text)) => {
                    match waiting.last_mut() {
                        Some((last, all, None)) if *last == step && all.len() < LARGEST_REPORT => {
                            all.push_str(&text);
                        }
                        _ => waiting.push((step, text, None)),
                    }
                    continue;
                }
            },
            _ = beat.tick() => {}
        }
        if waiting.is_empty() {
            quiet += 1;
            if quiet >= QUIET_BEATS {
                quiet = 0;
                if let Err(Refused::NotOurs) = server.report(&job, &json!({})).await {
                    lost.send_replace(true);
                    return;
                }
            }
            continue;
        }
        quiet = 0;
        for (step, text, status) in std::mem::take(&mut waiting) {
            let body = json!({ "step": step, "text": text, "status": status });
            let mut tries = 0;
            loop {
                match server.report(&job, &body).await {
                    Ok(()) => break,
                    Err(Refused::NotOurs) => {
                        lost.send_replace(true);
                        return;
                    }
                    Err(Refused::Other(error)) if tries < 10 => {
                        eprintln!("{error}");
                        tries += 1;
                        tokio::time::sleep(Duration::from_secs(3)).await;
                    }
                    Err(Refused::Other(_)) => break,
                }
            }
        }
    }
}

/// Removes a job's folder when it goes out of scope, however the job ended.
struct Folder(std::path::PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn do_job(
    config: &Config,
    server: &Server,
    job: &Job,
    news: mpsc::Sender<News>,
    canceled: watch::Receiver<bool>,
) -> Result<(), Failure> {
    let folder = Folder(config.folder.join(format!("slipway-job-{}", job.id)));
    let (work, aside) = (folder.0.join("work"), folder.0.join("aside"));
    tokio::fs::create_dir_all(&work).await?;
    tokio::fs::create_dir_all(&aside).await?;
    let say = async |text: String| {
        let _ = news.send(News::Text(0, format!("{text}\n"))).await;
    };

    let (url, header) = server.repository(job);
    check_out(&work, &url, &header, &job.sha)
        .await
        .map_err(|e| format!("Could not get the code: {e}"))?;
    for input in &job.inputs {
        say(format!("Unpacking {}", input.name)).await;
        let file = folder.0.join("input.tar.gz");
        server.get_artifact(&job.id, &input.id, &file).await?;
        unpack(file, work.clone(), config.disk).await?;
    }
    if !config.on_host {
        say(format!("Using the image {}", job.image)).await;
    }
    let machine = Machine::start(config, &job.id, &job.image, &work).await;
    let machine = machine.map_err(|e| format!("Could not start: {e}"))?;
    let result = steps(
        &machine,
        server,
        job,
        &news,
        canceled,
        (&work, &aside, &folder.0),
    )
    .await;
    machine.end().await;
    result
}

async fn steps(
    machine: &Machine,
    server: &Server,
    job: &Job,
    news: &mpsc::Sender<News>,
    mut canceled: watch::Receiver<bool>,
    (work, aside, spare): (&Path, &Path, &Path),
) -> Result<(), Failure> {
    let mask = Arc::new(Mask::new(job.secrets.values()));
    let mut variables = job.variables.clone();
    variables.extend(job.secrets.clone());
    let mut failed = None;
    for (number, step) in job.steps.iter().enumerate() {
        let _ = news.send(News::Status(number, "running")).await;
        let mut child = machine.step(&step.run, work, &variables)?;
        let output = child.stdout.take().ok_or("the step has no output")?;
        let errors = child.stderr.take().ok_or("the step has no output")?;
        let pass_on = |from| tokio::spawn(pass_on(from, number, mask.clone(), news.clone()));
        let readers = [
            pass_on(Source::Output(output)),
            pass_on(Source::Errors(errors)),
        ];
        let status = tokio::select! {
            status = child.wait() => status?,
            _ = canceled.changed() => {
                machine.kill(&mut child).await;
                return Err("canceled".into());
            }
            () = machine.outgrown() => {
                machine.kill(&mut child).await;
                return Err("The files of this job take more room than it may use.".into());
            }
        };
        for reader in readers {
            // Something left running in the background can hold on to the output for ever.
            let _ = timeout(Duration::from_secs(5), reader).await;
        }
        let word = if status.success() { "passed" } else { "failed" };
        let _ = news.send(News::Status(number, word)).await;
        if !status.success() && machine.has_ended().await {
            return Err("The job used up its memory, or started too many programs.".into());
        }
        if !status.success() {
            let code = status
                .code()
                .map_or("a signal".into(), |code| format!("code {code}"));
            failed = Some(format!("Step {} ended with {code}.", number + 1));
            break;
        }
    }

    // Kept even after a failure, as that is when a report is worth the most.
    let last = job.steps.len().saturating_sub(1);
    for path in &job.artifacts {
        let file = spare.join("artifact.tar.gz");
        let text = if machine.pack(path, work, aside, &file).await? {
            server.send_artifact(&job.id, path, &file).await?;
            format!("Kept {path}\n")
        } else {
            format!("There is no {path} to keep\n")
        };
        let _ = news.send(News::Text(last, text)).await;
    }
    failed.map_or(Ok(()), |reason| Err(reason.into()))
}

enum Source {
    Output(tokio::process::ChildStdout),
    Errors(tokio::process::ChildStderr),
}

async fn pass_on(from: Source, step: usize, mask: Arc<Mask>, news: mpsc::Sender<News>) {
    match from {
        Source::Output(from) => lines(from, step, &mask, &news).await,
        Source::Errors(from) => lines(from, step, &mask, &news).await,
    }
}

/// Sends on whole lines only, as a secret that arrives in two parts could not be recognised.
async fn lines(
    mut from: impl AsyncRead + Unpin,
    step: usize,
    mask: &Mask,
    news: &mpsc::Sender<News>,
) {
    let mut held = Vec::new();
    let mut buffer = vec![0; 16 * 1024];
    loop {
        let read = from.read(&mut buffer).await.unwrap_or(0);
        held.extend_from_slice(&buffer[..read]);
        let end = match held.iter().rposition(|b| *b == b'\n') {
            _ if read == 0 || held.len() > LONGEST_LINE => held.len(),
            Some(end) => end + 1,
            None => continue,
        };
        if end > 0 {
            let whole: Vec<u8> = held.drain(..end).collect();
            let text = mask.hide(&String::from_utf8_lossy(&whole));
            if news.send(News::Text(step, text)).await.is_err() {
                return;
            }
        }
        if read == 0 {
            return;
        }
    }
}
