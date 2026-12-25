//! Carries out pipeline jobs for a Slipway server. It asks the server for work, so it needs
//! no open port and can stand behind a firewall. See docs/PIPELINES.md.

mod machine;
mod mask;
mod server;
mod work;

use std::{env, path::PathBuf, sync::Arc, time::Duration};

use tokio::sync::watch;

use crate::server::Server;

pub struct Config {
    /// Run steps right on this computer instead of in containers.
    pub on_host: bool,
    /// Shell for steps on this computer.
    pub shell: String,
    pub folder: PathBuf,
    pub memory: String,
    pub cpus: String,
    pub network: String,
}

type Failure = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let var = |name: &str, default: &str| env::var(name).unwrap_or_else(|_| default.into());
    let needed = |name: &str| env::var(name).map_err(|_| format!("Set {name} first."));
    let url = needed("SLIPWAY_URL")?;
    let token = needed("SLIPWAY_RUNNER_TOKEN")?;
    let labels = var("SLIPWAY_RUNNER_LABELS", "");
    let labels = labels
        .split(',')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned);
    let server = Arc::new(Server::new(&url, &token, labels.collect())?);
    let config = Arc::new(Config {
        on_host: var("SLIPWAY_RUNNER_MODE", "container") == "host",
        shell: var("SLIPWAY_RUNNER_SHELL", "sh"),
        folder: var("SLIPWAY_RUNNER_DIR", &env::temp_dir().to_string_lossy()).into(),
        memory: var("SLIPWAY_RUNNER_MEMORY", "2g"),
        cpus: var("SLIPWAY_RUNNER_CPUS", "2"),
        network: var("SLIPWAY_RUNNER_NETWORK", "bridge"),
    });
    let at_once: usize = var("SLIPWAY_RUNNER_JOBS", "1").parse()?;
    if config.on_host {
        println!("Jobs run right on this computer. Only do this for people you trust with it.");
    }
    println!("Waiting for jobs from {url}");

    let (stop, stopping) = watch::channel(false);
    let lanes: Vec<_> = (0..at_once.clamp(1, 64))
        .map(|_| tokio::spawn(lane(config.clone(), server.clone(), stopping.clone())))
        .collect();
    asked_to_stop().await;
    println!("Stopping");
    stop.send_replace(true);
    for lane in lanes {
        lane.await?;
    }
    Ok(())
}

/// Does one job after another until the runner is stopped.
async fn lane(config: Arc<Config>, server: Arc<Server>, mut stopping: watch::Receiver<bool>) {
    while !*stopping.borrow() {
        let claimed = tokio::select! {
            claimed = server.claim() => claimed,
            _ = stopping.changed() => break,
        };
        match claimed {
            Ok(Some(job)) => {
                println!("{}: started", job.title);
                let title = job.title.clone();
                let outcome = work::carry_out(&config, &server, job, stopping.clone()).await;
                println!("{title}: {outcome}");
            }
            Ok(None) => {}
            Err(error) => {
                eprintln!("{error}");
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(10)) => {}
                    _ = stopping.changed() => break,
                }
            }
        }
    }
}

/// Waits for Ctrl+C, or for the signal that containers and services are stopped with.
async fn asked_to_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
