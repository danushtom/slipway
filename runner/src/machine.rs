//! Where the steps of a job run: in a container of their own, or right on this computer.

use std::{
    collections::BTreeMap,
    env,
    fs::File,
    path::{Path, PathBuf},
    process::Stdio,
};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
};

use crate::{Config, Failure, sandbox};

/// The folder inside a container that holds the repository.
const INSIDE: &str = "/workspace";
/// As the server has it.
const LARGEST_ARTIFACT: u64 = 1024 * 1024 * 1024;

pub enum Machine {
    Container {
        name: String,
        /// Set in a sandbox: how many bytes its files may take.
        limit: Option<u64>,
    },
    Host {
        shell: String,
    },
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
        let machine = Self::Container {
            name: name.clone(),
            limit: config.sandbox.then_some(config.disk),
        };
        if let Some(images) = &config.images {
            images.ready(image).await?;
        }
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
        if config.sandbox {
            create.args(sandbox::walls(config));
        }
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
            Self::Container { name, .. } => {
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
            Self::Container {
                name,
                limit: Some(_),
            } => return pack_inside(name, &path, to).await,
            Self::Container { name, .. } => {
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

    /// Returns once its files take more room than they may, which for most machines is never.
    pub async fn outgrown(&self) {
        match self {
            Self::Container {
                name,
                limit: Some(limit),
            } => sandbox::outgrown(name, *limit).await,
            _ => std::future::pending().await,
        }
    }

    /// Whether the machine is no longer there for further steps.
    pub async fn has_ended(&self) -> bool {
        match self {
            Self::Container {
                name,
                limit: Some(_),
            } => sandbox::has_ended(name).await,
            _ => false,
        }
    }

    pub async fn end(&self) {
        if let Self::Container { name, .. } = self {
            let _ = done(Command::new("docker").args(["rm", "--force", "--volumes", name])).await;
        }
    }
}

/// Packs inside the sandbox, as its files can't be seen from outside. What comes out was made by
/// the job and is only passed on.
async fn pack_inside(name: &str, path: &str, to: &Path) -> Result<bool, Failure> {
    const NOT_THERE: i32 = 44;
    if path.starts_with('-') {
        return Err("the name of an artifact can't begin with a dash".into());
    }
    let script = format!("[ -e \"$1\" ] || exit {NOT_THERE}; tar -czf - \"$1\"");
    let mut child = Command::new("docker")
        .args(["exec", "--user", "0", "--workdir", INSIDE, name])
        .args(["sh", "-c", &script, "sh", path])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let output = child.stdout.take().ok_or("the sandbox has no output")?;
    let mut file = tokio::fs::File::create(to).await?;
    let written = tokio::io::copy(&mut output.take(LARGEST_ARTIFACT + 1), &mut file).await?;
    if written > LARGEST_ARTIFACT {
        return Err(format!("{path} is larger than 1 GB").into());
    }
    tokio::io::AsyncWriteExt::flush(&mut file).await?;
    let status = child.wait().await?;
    match status.code() {
        Some(0) => Ok(true),
        Some(NOT_THERE) => Ok(false),
        _ => Err(format!("could not pack {path}; the image needs to have tar").into()),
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

/// Unpacks an artifact. Entries that would land outside the folder are left out, and one that
/// grows beyond `limit` bytes fails: a few kilobytes can be packed to fill any disk.
pub async fn unpack(from: PathBuf, folder: PathBuf, limit: u64) -> Result<(), Failure> {
    let work = move || {
        let content = std::io::Read::take(GzDecoder::new(File::open(from)?), limit);
        tar::Archive::new(content).unpack(folder)
    };
    Ok(tokio::task::spawn_blocking(work).await??)
}
