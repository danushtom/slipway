//! What it takes to run the code of strangers: every job in a sandbox of its own (gVisor), with
//! no way to this computer, its network or the cloud it stands in.
//!
//! The walls are gVisor and the firewall that `deploy/build-machine.sh` sets up. This part makes
//! sure that they are there before any job is taken, fetches images, and watches the disk.

use std::{
    collections::VecDeque,
    net::{IpAddr, TcpListener, UdpSocket},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use tokio::{process::Command, sync::Mutex, time::timeout};

use crate::{Config, Failure};

/// The runtime as Docker knows it.
pub const RUNTIME: &str = "runsc";
const PROBE: &str = "busybox:stable";
const LONGEST_PULL: Duration = Duration::from_secs(600);

/// Asked for by address, because gVisor can't use the name server that Docker runs itself.
const NAME_SERVERS: [&str; 2] = ["1.1.1.1", "8.8.8.8"];

/// How each container of a job is made, on top of what every mode has.
pub fn walls(config: &Config) -> Vec<String> {
    let mut args: Vec<String> = ["--runtime", RUNTIME, "--pull", "never"]
        .map(Into::into)
        .into();
    // Without swap, memory that is used up ends the job instead of slowing down the others.
    args.extend(["--memory-swap".into(), config.memory.clone()]);
    args.extend(["--cap-drop", "NET_RAW", "--log-driver", "none"].map(Into::into));
    for server in NAME_SERVERS {
        args.extend(["--dns".into(), server.into()]);
    }
    args
}

async fn docker(args: &[&str]) -> Result<String, Failure> {
    let output = Command::new("docker")
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("could not run docker: {e}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    let reason = String::from_utf8_lossy(&output.stderr);
    let mut lines = reason.trim().lines().rev();
    // Docker ends with a hint on how to use it, which helps nobody here.
    let line = lines.find(|line| !line.starts_with("See '") && !line.is_empty());
    Err(line.unwrap_or("docker failed").into())
}

/// The address under which others in the same network find this computer.
fn own_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    // Sends nothing; it only makes the system choose the way out.
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// Refuses to go on unless jobs are locked in: a trial job tries to reach this computer, and the
/// address where clouds hand out the keys of a server.
pub async fn check(config: &Config) -> Result<(), Failure> {
    let known = docker(&["info", "--format", "{{json .Runtimes}}"]).await?;
    if !known.contains(&format!("\"{RUNTIME}\"")) {
        return Err(
            "Docker doesn't know gVisor (runsc). Run deploy/build-machine.sh first.".into(),
        );
    }
    if config.network != "bridge" {
        return Err("The sandbox mode needs SLIPWAY_RUNNER_NETWORK to be bridge.".into());
    }
    let door = TcpListener::bind("0.0.0.0:0")?;
    let port = door.local_addr()?.port();
    let own = own_address().ok_or("This computer has no network.")?;
    if docker(&["image", "inspect", PROBE]).await.is_err() {
        docker(&["pull", "--quiet", PROBE]).await?;
    }
    let script = format!(
        "nc -z -w 3 {own} {port} && echo OPEN; \
         gate=$(ip route | awk '/default/ {{ print $3 }}'); nc -z -w 3 $gate {port} && echo OPEN; \
         nc -z -w 3 169.254.169.254 80 && echo OPEN; echo TRIED"
    );
    let mut args: Vec<String> = ["run", "--rm", "--network", "bridge", "--memory"]
        .map(Into::into)
        .into();
    args.push(config.memory.clone());
    args.extend(walls(config));
    // Nothing would be shown otherwise.
    args.extend(["--log-driver", "local", PROBE, "sh", "-c", &script].map(Into::into));
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let said = docker(&args)
        .await
        .map_err(|e| format!("The sandbox does not work: {e}"))?;
    if said.contains("OPEN") || !said.contains("TRIED") {
        return Err("Jobs could reach this computer or its network. \
                    Run deploy/build-machine.sh, which closes that, and start again."
            .into());
    }
    Ok(())
}

/// The images that jobs have asked for, oldest first. Strangers choose them, so they would fill
/// the disk; those used least recently go. Only images fetched here are ever removed.
pub struct Images {
    list: PathBuf,
    fetched: Mutex<VecDeque<String>>,
    most: usize,
    largest: u64,
}

impl Images {
    /// `folder` keeps the list over a restart.
    pub fn new(folder: &Path, most: usize, largest: u64) -> Self {
        let list = folder.join("slipway-images");
        let known = std::fs::read_to_string(&list).unwrap_or_default();
        Self {
            fetched: Mutex::new(known.lines().map(Into::into).collect()),
            list,
            most,
            largest,
        }
    }

    pub async fn ready(&self, image: &str) -> Result<(), Failure> {
        let there = docker(&["image", "inspect", "--format", "{{.Size}}", image]).await;
        let is_new = there.is_err();
        if is_new {
            let args = ["pull", "--quiet", image];
            timeout(LONGEST_PULL, docker(&args))
                .await
                .map_err(|_| "fetching the image took too long")??;
        }
        let mut fetched = self.fetched.lock().await;
        let known = fetched.iter().position(|name| name == image);
        if known.is_some() || is_new {
            if let Some(at) = known {
                fetched.remove(at);
            }
            fetched.push_back(image.to_owned());
        }
        let size = docker(&["image", "inspect", "--format", "{{.Size}}", image]).await?;
        let too_big = size.parse::<u64>().unwrap_or(0) > self.largest;
        if too_big {
            fetched.retain(|name| name != image);
            if is_new {
                let _ = docker(&["image", "rm", image]).await;
            }
        }
        while fetched.len() > self.most {
            if let Some(oldest) = fetched.pop_front() {
                // One that another job is using stays, and is no longer ours to remove.
                let _ = docker(&["image", "rm", &oldest]).await;
            }
        }
        let names: Vec<&str> = fetched.iter().map(String::as_str).collect();
        let _ = std::fs::write(&self.list, names.join("\n"));
        if too_big {
            return Err("the image is larger than a job's disk".into());
        }
        Ok(())
    }
}

/// Whether a sandbox has come to an end by itself. Out of memory, all of it stops at once. Asks
/// for something to be done there, as Docker is a little late to say that it isn't running.
pub async fn has_ended(name: &str) -> bool {
    docker(&["exec", name, "true"]).await.is_err()
}

/// Returns once the files of a container take more room than they may.
pub async fn outgrown(name: &str, limit: u64) {
    loop {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let args = ["container", "inspect", "--size", "--format", "{{.SizeRw}}"];
        if let Ok(size) = docker(&[&args[..], &[name]].concat()).await
            && size.parse::<u64>().is_ok_and(|size| size > limit)
        {
            return;
        }
    }
}
