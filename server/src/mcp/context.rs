//! How tools reach the rest of Slipway: through its own API, as the person who connected the
//! app. So every check that holds for people holds for AI apps too.

use std::time::Duration;

use axum::{
    Router,
    body::{Body, Bytes},
    http::{Method, Request, header},
};
use http_body_util::{BodyExt, Limited};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use tower::ServiceExt;

use super::names::{Place, Project, Sprint};
use crate::{auth::Acting, store::percent_encode};

/// More than any model could read. Larger files are for downloading.
const MAX_ANSWER: usize = 8 * 1024 * 1024;

/// Why a tool could not do what it was asked, in words that help to do better.
#[derive(Debug)]
pub struct Trouble(pub String);

impl From<String> for Trouble {
    fn from(reason: String) -> Self {
        Self(reason)
    }
}

impl From<&str> for Trouble {
    fn from(reason: &str) -> Self {
        Self(reason.to_owned())
    }
}

pub type Answer<T = Value> = Result<T, Trouble>;

#[derive(Clone)]
pub struct Context {
    api: Router,
    acting: Acting,
    /// The one organisation it can reach. AI apps can reach all that their person belongs to, but
    /// the assistant belongs to the organisation it was opened in.
    only: Option<String>,
    pub base_url: String,
}

/// Text that goes into an address as a value of its own.
pub fn part(text: &str) -> String {
    percent_encode(text)
}

impl Context {
    pub fn new(api: Router, acting: Acting, base_url: String) -> Self {
        Self {
            api,
            acting,
            only: None,
            base_url,
        }
    }

    /// The same, for one organisation.
    pub fn within(&self, org: &str) -> Self {
        Self {
            only: Some(org.to_lowercase()),
            ..self.clone()
        }
    }

    /// Whether an address belongs to where it may go.
    fn reaches(&self, path: &str) -> bool {
        let Some(only) = &self.only else { return true };
        let path = path.split('?').next().unwrap_or_default();
        let mut parts = path.split('/').skip(1);
        match (parts.next(), parts.next()) {
            (Some("orgs"), None) | (Some("me"), _) => true,
            (Some("orgs"), Some(org)) => org.eq_ignore_ascii_case(only),
            _ => false,
        }
    }

    pub fn can_write(&self) -> bool {
        self.acting.can_write
    }

    pub fn user_id(&self) -> String {
        self.acting.user.id.to_hex()
    }

    pub async fn raw(&self, method: Method, path: &str, kind: &str, body: Body) -> Answer<Bytes> {
        if !self.reaches(path) {
            return Err("That is outside the organisation that is open here.".into());
        }
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, kind)
            .extension(self.acting.clone())
            .body(body)
            .map_err(|_| Trouble(format!("{path} is not an address.")))?;
        let response = match self.api.clone().oneshot(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        };
        let status = response.status();
        let body = Limited::new(response.into_body(), MAX_ANSWER).collect();
        let body = tokio::time::timeout(Duration::from_secs(60), body).await;
        let body = body.map_err(|_| Trouble::from("That took too long."))?;
        let body = body.map_err(|_| Trouble::from("That is too much to read here."))?;
        let body = body.to_bytes();
        if status.is_success() {
            return Ok(body);
        }
        let reason = serde_json::from_slice::<Value>(&body).ok();
        let reason = reason.as_ref().and_then(|body| body["error"].as_str());
        Err(Trouble(reason.map_or_else(
            || format!("Slipway answered with {status}."),
            str::to_owned,
        )))
    }

    pub async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &impl Serialize,
    ) -> Answer<T> {
        let body = serde_json::to_vec(body).map_err(|e| Trouble(e.to_string()))?;
        let answer = self
            .raw(method, path, "application/json", body.into())
            .await?;
        let answer: &[u8] = if answer.is_empty() { b"null" } else { &answer };
        serde_json::from_slice(answer).map_err(|_| "The answer is not something to read.".into())
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Answer<T> {
        self.send(Method::GET, path, &Value::Null).await
    }

    /// All projects the person can open, with their organisation.
    pub async fn projects(&self) -> Answer<Vec<(Value, Vec<Value>)>> {
        let mut all = Vec::new();
        for org in self.get::<Vec<Value>>("/orgs").await? {
            let slug = org["slug"].as_str().unwrap_or_default();
            if self.only.as_deref().is_some_and(|only| only != slug) {
                continue;
            }
            let projects = self.get(&format!("/orgs/{slug}/projects")).await?;
            all.push((org, projects));
        }
        Ok(all)
    }

    /// Finds a project by "WEB", by "acme/WEB" or by its name. Without any of these it is
    /// the only one there is.
    pub async fn place(&self, project: Option<&str>) -> Answer<Place> {
        let wanted = project.map(str::trim).filter(|project| !project.is_empty());
        if let Some((org, key)) = wanted.and_then(|project| project.split_once('/')) {
            return Ok(Place {
                org: part(&org.to_lowercase()),
                key: part(&key.to_uppercase()),
            });
        }
        let mut found = Vec::new();
        for (org, projects) in self.projects().await? {
            for project in projects {
                let is = |name: &str| {
                    let name = project[name].as_str().unwrap_or_default();
                    wanted.is_none_or(|wanted| name.eq_ignore_ascii_case(wanted))
                };
                if is("key") || is("name") {
                    let word = |value: &Value| value.as_str().unwrap_or_default().to_owned();
                    found.push(Place {
                        org: word(&org["slug"]),
                        key: word(&project["key"]),
                    });
                }
            }
        }
        if found.len() == 1 {
            return Ok(found.remove(0));
        }
        let names: Vec<String> = found
            .iter()
            .map(|p| format!("{}/{}", p.org, p.key))
            .collect();
        Err(match (wanted, names.is_empty()) {
            (Some(wanted), true) => {
                format!("There is no project {wanted} that you can open. list_projects shows them.")
            }
            (None, true) => "There are no projects that you can open.".into(),
            _ => format!("Say which project you mean: {}.", names.join(", ")),
        }
        .into())
    }

    /// The project and number in a key, such as "WEB-12", "acme/WEB-12", or "12" with a
    /// project beside it.
    pub async fn item(&self, key: &str, project: Option<&str>) -> Answer<(Place, i64)> {
        let key = key.trim();
        let (before, number) = match key.rsplit_once('-') {
            Some((before, number)) => (Some(before), number),
            None => (project, key.trim_start_matches('#')),
        };
        let number = number.parse::<i64>().ok().filter(|number| *number > 0);
        let number = number.ok_or_else(|| {
            Trouble(format!(
                "{key} is not the key of an item. One looks like WEB-12."
            ))
        })?;
        Ok((self.place(before).await?, number))
    }

    /// A project with all the names in it.
    pub async fn project(&self, place: Place) -> Answer<Project> {
        let about = self.get(&place.at("")).await?;
        let sprints: Vec<Sprint> = self.get(&place.at("/sprints")).await?;
        Ok(Project::new(place, about, sprints, self.user_id()))
    }
}
