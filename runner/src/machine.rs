//! Where the steps of a job run: in a container of their own, or right on this computer.

use std::{
    collections::BTreeMap,
    env,
    fs::File,
    path::{Path, PathBuf},
    process::Stdio,
};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use tokio::process::{Child, Command};

use crate::{Config, Failure};

/// The folder inside a container that holds the repository.
const INSIDE: &str = "/workspace";

pub enum Machine {
    Container { name: String },
    Host { shell: String },
}

/// Runs a command to its end. If it fails, what it wrote becomes the reason.
async fn done(command: &mut Command) -> Result<(), Failure> {
    let output = command
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await;
    let output =
        output.map_err(|e| format!("could not run {:?}: {e}", command.as_std().get_program()))?;
    if output.status.success() {
        return Ok(());
    }
    let reason = String::from_utf8_lossy(&output.stderr);
    let lines: Vec<_> = reason.trim().lines().rev().take(3).collect();
    Err(lines.into_iter().rev().collect::<Vec<_>>().join(" ").into())
}

pub async fn check_out(folder: &Path, url: &str, header: &str, sha: &str) -> Result<(), Failure> {
    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        command
            .current_dir(folder)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            // Settings in the environment stay out of the list of running programs, and out
            // of the folder that the job gets to see.
            .env("GIT_CONFIG_COUNT", "2")
            .env("GIT_CONFIG_KEY_0", "http.extraHeader")
            .env("GIT_CONFIG_VALUE_0", header)
            .env("GIT_CONFIG_KEY_1", "core.autocrlf")
            .env("GIT_CONFIG_VALUE_1", "false")
            .args(args);
        command
    };
    done(&mut git(&["init", "--quiet"])).await?;
    done(&mut git(&["fetch", "--quiet", "--depth=1", url, sha])).await?;
    done(&mut git(&[
        "-c",
        "advice.detachedHead=false",
        "checkout",
        "--quiet",
        "FETCH_HEAD",
    ]))
    .await
}

impl Machine {
    /// Gets ready to run steps on the files in `folder`.
    pub async fn start(
        config: &Config,
        job: &str,
        image: &str,
        folder: &Path,
    ) -> Result<Self, Failure> {
        if config.on_host {
            return Ok(Self::Host {
                shell: config.shell.clone(),
            });
        }
        let name = format!("slipway-job-{job}");
        let machine = Self::Container { name: name.clone() };
        let mut create = Command::new("docker");
        create.args(["create", "--quiet", "--init", "--name", &name]);
        create.args(["--workdir", INSIDE, "--network", &config.network]);
        create.args([
            "--memory",
            &config.memory,
            "--cpus",
            &config.cpus,
            "--pids-limit",
            "2048",
        ]);
        create.args(["--security-opt", "no-new-privileges"]);
        // Only keeps the container there; the steps are run inside it one by one.
        create.args([
            "--entrypoint",
            "sh",
            image,
            "-c",
            "while :; do sleep 3600; done",
        ]);
        let ready = async {
            done(&mut create).await?;
            let from = format!("{}/.", folder.display());
            done(Command::new("docker").args(["cp", &from, &format!("{name}:{INSIDE}")])).await?;
            done(Command::new("docker").args(["start", &name])).await
        };
        if let Err(error) = ready.await {
            machine.end().await;
            return Err(error);
        }
        Ok(machine)
    }

    pub fn step(
        &self,
        script: &str,
        folder: &Path,
        variables: &BTreeMap<String, String>,
    ) -> Result<Child, Failure> {
        let mut command = match self {
            Self::Container { name } => {
                let mut command = Command::new("docker");
                command.args(["exec", "--user", "0"]);
                // Only the names go on the command line. Docker takes the values from the
                // environment, where other programs cannot see them.
                for variable in variables.keys() {
                    command.args(["--env", variable]);
                }
                command.args([name, "sh", "-e", "-c", script]);
                command
            }
            Self::Host { shell } => {
                let mut command = Command::new(shell);
                command
                    .args(["-e", "-c", script])
                    .current_dir(folder)
                    .env_clear();
                // What programs need to work at all, but none of the runner's own settings.
                for (name, value) in env::vars_os() {
                    if !name
                        .to_string_lossy()
                        .to_uppercase()
                        .starts_with("SLIPWAY_")
                    {
                        command.env(name, value);
                    }
                }
                #[cfg(unix)]
                command.process_group(0);
                command
            }
        };
        command
            .envs(variables)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        Ok(command
            .spawn()
            .map_err(|e| format!("could not start the step: {e}"))?)
    }

    /// Ends a step together with everything it started.
    pub async fn kill(&self, child: &mut Child) {
        if let (Self::Host { .. }, Some(id)) = (self, child.id()) {
            let mut killer = if cfg!(windows) {
                let mut command = Command::new("taskkill");
                command.args(["/T", "/F", "/PID", &id.to_string()]);
                command
            } else {
                let mut command = Command::new("kill");
                command.args(["-KILL", "--", &format!("-{id}")]);
                command
            };
            let _ = done(&mut killer).await;
        }
        let _ = child.kill().await;
    }

    /// Packs a file or folder from the workspace. Returns false when it is not there.
    /// `aside` is an empty folder to use along the way.
    pub async fn pack(
        &self,
        path: &str,
        folder: &Path,
        aside: &Path,
        to: &Path,
    ) -> Result<bool, Failure> {
        let path = path.trim_end_matches('/').to_owned();
        let from = match self {
            Self::Container { name } => {
                let copy = aside.join(&path);
                if let Some(parent) = copy.parent() {
                    tokio::fs::create_dir_all(parent).await?;
                }
                let inside = format!("{name}:{INSIDE}/{path}");
                let copied = done(Command::new("docker").args(["cp", &inside]).arg(&copy)).await;
                match copied {
                    Err(error) if error.to_string().contains("Could not find the file") => {
                        return Ok(false);
                    }
                    other => other?,
                }
                copy
            }
            Self::Host { .. } => folder.join(&path),
        };
        if !from.exists() {
            return Ok(false);
        }
        let to = to.to_owned();
        tokio::task::spawn_blocking(move || pack(&from, &path, &to)).await??;
        Ok(true)
    }

    pub async fn end(&self) {
        if let Self::Container { name } = self {
            let _ = done(Command::new("docker").args(["rm", "--force", "--volumes", name])).await;
        }
    }
}

fn pack(from: &Path, name: &str, to: &Path) -> std::io::Result<()> {
    let mut archive = tar::Builder::new(GzEncoder::new(File::create(to)?, Compression::default()));
    archive.follow_symlinks(false);
    if from.is_dir() {
        archive.append_dir_all(name, from)?;
    } else {
        archive.append_path_with_name(from, name)?;
    }
    archive.into_inner()?.finish()?;
    Ok(())
}

/// Unpacks an artifact. Entries that would land outside the folder are left out.
pub async fn unpack(from: PathBuf, folder: PathBuf) -> Result<(), Failure> {
    let work = move || tar::Archive::new(GzDecoder::new(File::open(from)?)).unpack(folder);
    Ok(tokio::task::spawn_blocking(work).await??)
}
