//! Talks to the Slipway server.

use std::{collections::BTreeMap, path::Path, time::Duration};

use base64::Engine;
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;

use crate::Failure;

#[derive(Deserialize)]
pub struct Step {
    pub run: String,
}

#[derive(Deserialize)]
pub struct Input {
    pub id: String,
    pub name: String,
}

#[derive(Deserialize)]
pub struct Job {
    pub id: String,
    pub title: String,
    pub image: String,
    pub steps: Vec<Step>,
    pub variables: BTreeMap<String, String>,
    pub secrets: BTreeMap<String, String>,
    pub artifacts: Vec<String>,
    pub inputs: Vec<Input>,
    pub timeout_minutes: u64,
    repo: String,
    pub sha: String,
    token: String,
}

pub struct Server {
    client: Client,
    url: String,
    token: String,
    labels: Vec<String>,
}

/// Why a report did not go through.
pub enum Refused {
    /// The job was stopped or given to someone else.
    NotOurs,
    Other(Failure),
}

async fn explained(response: Response) -> Result<Response, Failure> {
    if response.status().is_success() {
        return Ok(response);
    }
    let status = response.status();
    let body: serde_json::Value = response.json().await.unwrap_or_default();
    let reason = body["error"].as_str().unwrap_or("no reason given");
    Err(format!("The server replied with {status}: {reason}").into())
}

impl Server {
    pub fn new(url: &str, token: &str, labels: Vec<String>) -> Result<Self, Failure> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()?;
        let url = url.trim_end_matches('/').to_owned();
        Ok(Self {
            client,
            url,
            token: token.trim().to_owned(),
            labels,
        })
    }

    fn post(&self, path: &str) -> RequestBuilder {
        self.client
            .post(format!("{}/api/runner/{path}", self.url))
            .bearer_auth(&self.token)
    }

    /// Waits a while for a job.
    pub async fn claim(&self) -> Result<Option<Job>, Failure> {
        let offer = json!({ "labels": self.labels, "version": env!("CARGO_PKG_VERSION") });
        let response = self
            .post("claim")
            .timeout(Duration::from_secs(60))
            .json(&offer)
            .send();
        let response = explained(response.await?).await?;
        if response.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        Ok(Some(response.json().await?))
    }

    async fn tell(&self, path: &str, body: &serde_json::Value) -> Result<(), Refused> {
        let other = |e: reqwest::Error| Refused::Other(e.into());
        let request = self.post(path).timeout(Duration::from_secs(30)).json(body);
        let response = request.send().await.map_err(other)?;
        if response.status() == StatusCode::CONFLICT {
            return Err(Refused::NotOurs);
        }
        explained(response).await.map(drop).map_err(Refused::Other)
    }

    pub async fn report(&self, job: &str, body: &serde_json::Value) -> Result<(), Refused> {
        self.tell(&format!("jobs/{job}/report"), body).await
    }

    pub async fn finish(
        &self,
        job: &str,
        error: Option<&str>,
        passed: bool,
    ) -> Result<(), Refused> {
        self.tell(
            &format!("jobs/{job}/finish"),
            &json!({ "passed": passed, "error": error }),
        )
        .await
    }

    pub async fn send_artifact(&self, job: &str, name: &str, file: &Path) -> Result<(), Failure> {
        let contents = tokio::fs::File::open(file).await?;
        let size = contents.metadata().await?.len();
        let request = self
            .client
            .put(format!("{}/api/runner/jobs/{job}/artifacts", self.url))
            .query(&[("name", name)])
            .bearer_auth(&self.token)
            .header(reqwest::header::CONTENT_LENGTH, size)
            .body(reqwest::Body::wrap_stream(ReaderStream::new(contents)));
        explained(request.send().await?).await.map(drop)
    }

    pub async fn get_artifact(&self, job: &str, id: &str, to: &Path) -> Result<(), Failure> {
        let url = format!("{}/api/runner/jobs/{job}/artifacts/{id}", self.url);
        let request = self.client.get(url).bearer_auth(&self.token);
        let mut response = explained(request.send().await?).await?;
        let mut file = tokio::fs::File::create(to).await?;
        while let Some(chunk) = response.chunk().await? {
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok(())
    }

    /// The address of a job's repository, and the header that opens it.
    pub fn repository(&self, job: &Job) -> (String, String) {
        let login = base64::engine::general_purpose::STANDARD.encode(format!("job:{}", job.token));
        (
            format!("{}{}", self.url, job.repo),
            format!("Authorization: Basic {login}"),
        )
    }
}
