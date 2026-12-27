//! What people agree to, and who runs this server. The texts are built in and filled with
//! the operator's details, or come from a folder of the operator's own.

use std::{net::IpAddr, path::PathBuf};

use mongodb::bson::{DateTime, doc};
use serde::Serialize;

use crate::{
    auth::digest,
    config::Config,
    db::Db,
    error::{ApiResult, bad},
    models::{Agreement, User},
};

/// The day the built-in texts last changed in a way that matters to people.
pub const BUILT_IN: &str = "2026-12-25";
const TERMS: &str = include_str!("../legal/terms.md");
const PRIVACY: &str = include_str!("../legal/privacy.md");
const PROCESSING: &str = include_str!("../legal/processing.md");

/// Who runs the server, as the law wants it to be told.
#[derive(Clone, Default)]
pub struct Operator {
    /// The person or company.
    pub name: String,
    /// Where post reaches them, in one line.
    pub address: String,
    pub email: String,
    /// The country whose law applies.
    pub country: String,
    /// The person who looks after complaints and privacy.
    pub officer: Option<String>,
    /// Companies that get to see data, such as the one that rents out the server.
    pub helpers: Option<String>,
    /// How many days backups are kept.
    pub backups: String,
    /// The day the texts last changed in a way that matters. A new day asks everyone again.
    pub date: String,
    /// A folder with texts of one's own: terms.md, privacy.md and processing.md. What is
    /// missing there is taken from the built-in ones.
    pub folder: Option<PathBuf>,
}

/// Everything people get to see.
#[derive(Clone, Debug, Serialize)]
pub struct Legal {
    pub name: String,
    pub address: String,
    pub email: String,
    pub officer: String,
    pub date: String,
    pub terms: String,
    pub privacy: String,
    pub processing: String,
}

impl Legal {
    /// Nothing, when the operator said nothing about themselves.
    pub fn new(config: &Config) -> Result<Option<Self>, String> {
        let Some(operator) = &config.operator else {
            return Ok(None);
        };
        let needed = [
            ("SLIPWAY_LEGAL_NAME", &operator.name),
            ("SLIPWAY_LEGAL_ADDRESS", &operator.address),
            ("SLIPWAY_LEGAL_EMAIL", &operator.email),
            ("SLIPWAY_LEGAL_COUNTRY", &operator.country),
        ];
        let missing: Vec<&str> = needed
            .iter()
            .filter(|(_, value)| value.trim().is_empty())
            .map(|(name, _)| *name)
            .collect();
        if !missing.is_empty() {
            return Err(format!("Also set {}.", missing.join(", ")));
        }
        if chrono::NaiveDate::parse_from_str(&operator.date, "%Y-%m-%d").is_err() {
            return Err("SLIPWAY_LEGAL_DATE has to be a day such as 2027-01-31.".into());
        }
        let officer = operator.officer.as_ref().unwrap_or(&operator.name);
        let read = |name: &str, built_in: &str| {
            let own = operator.folder.as_ref().map(|folder| folder.join(name));
            let text = match own.filter(|path| path.exists()) {
                Some(path) => std::fs::read_to_string(&path)
                    .map_err(|e| format!("Could not read {}: {e}", path.display()))?,
                None => built_in.to_owned(),
            };
            Ok::<_, String>(fill(&text, operator, officer, config))
        };
        Ok(Some(Self {
            name: operator.name.clone(),
            address: operator.address.clone(),
            email: operator.email.clone(),
            officer: officer.clone(),
            date: operator.date.clone(),
            terms: read("terms.md", TERMS)?,
            privacy: read("privacy.md", PRIVACY)?,
            processing: read("processing.md", PROCESSING)?,
        }))
    }

    /// Identifies exactly what was shown.
    fn fingerprint(&self) -> String {
        digest(&[&*self.terms, &*self.privacy, &*self.processing].join("\n---\n"))
    }

    /// Keeps a copy of the texts, to be able to show later what people agreed to.
    pub async fn keep(&self, db: &Db) -> ApiResult<()> {
        let since = doc! {
            "since": DateTime::now(), "date": &self.date, "terms": &self.terms,
            "privacy": &self.privacy, "processing": &self.processing,
        };
        db.legal_texts()
            .update_one(
                doc! { "_id": self.fingerprint() },
                doc! { "$setOnInsert": since },
            )
            .upsert(true)
            .await?;
        Ok(())
    }

    /// Someone's yes, provided it is to what is valid now.
    pub fn agree(&self, date: Option<&str>) -> ApiResult<Agreement> {
        if date != Some(self.date.as_str()) {
            return Err(bad(
                "Please read and agree to the terms first. Reload the page if you did.",
            ));
        }
        Ok(Agreement {
            date: self.date.clone(),
            text: self.fingerprint(),
            at: DateTime::now(),
        })
    }

    /// Whether someone still has to agree to what is valid now.
    pub fn asks(&self, user: &User) -> bool {
        user.agreed.as_ref().is_none_or(|yes| yes.date != self.date)
    }
}

/// Puts the details into a text. Lines that start with "?mail ", "?ai " or "?sso " are only for
/// servers that have it.
fn fill(text: &str, operator: &Operator, officer: &str, config: &Config) -> String {
    let sso = config.sso.as_ref().map(|sso| sso.name.as_str());
    let lines = text.lines().filter_map(|line| {
        if let Some(rest) = line.strip_prefix("?mail ") {
            return config.smtp_url.is_some().then_some(rest);
        }
        if let Some(rest) = line.strip_prefix("?ai ") {
            return config.ai.is_some().then_some(rest);
        }
        match line.strip_prefix("?sso ") {
            Some(rest) => sso.map(|_| rest),
            None => Some(line),
        }
    });
    let on_request = "write to us and we send you the list.";
    let mut helpers = operator.helpers.as_deref().unwrap_or(on_request).to_owned();
    if config.ai.is_some() && !helpers.contains("Anthropic") {
        const AI: &str =
            "Anthropic, PBC (answers of the AI, USA, only for organisations that turn it on)";
        helpers = match &operator.helpers {
            Some(helpers) => format!("{helpers}; {AI}"),
            None => format!("{AI}. For the others, {on_request}"),
        };
    }
    [
        ("{{name}}", operator.name.as_str()),
        ("{{address}}", &operator.address),
        ("{{email}}", &operator.email),
        ("{{country}}", &operator.country),
        ("{{officer}}", officer),
        ("{{helpers}}", &helpers),
        ("{{backups}}", &operator.backups),
        ("{{site}}", &config.base_url),
        ("{{sso}}", sso.unwrap_or_default()),
    ]
    .iter()
    .fold(
        lines.collect::<Vec<_>>().join("\n"),
        |text, (name, value)| text.replace(name, value),
    )
}

/// Whether an address is only for this computer or its own network.
pub fn is_local(url: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    let host = url.host_str().unwrap_or_default();
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private(),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local(),
        Err(_) => host == "localhost" || host.ends_with(".localhost"),
    }
}

/// Refuses to start a public server on which strangers could make accounts without being
/// told who runs it and on what terms.
pub fn check(config: &Config) -> Result<(), String> {
    if is_local(&config.base_url) {
        return Ok(());
    }
    if config.operator.is_none() {
        let what = "SLIPWAY_LEGAL_NAME, _ADDRESS, _EMAIL and _COUNTRY";
        if config.open_sign_up {
            return Err(format!(
                "Anyone could make an account on {}, but nobody could see who runs it, or the \
                 terms and privacy policy. Set {what}, or SLIPWAY_SIGN_UP=invited. See \
                 docs/LEGAL.md.",
                config.base_url
            ));
        }
        tracing::warn!(
            "People can't see who runs this server, nor any terms or privacy policy. Set {what}. \
             See docs/LEGAL.md."
        );
    }
    if !config.base_url.starts_with("https://") {
        tracing::warn!(
            "{} is not encrypted. Passwords can be read on the way. Use HTTPS.",
            config.base_url
        );
    } else if !config.secure_cookie {
        tracing::warn!("Set SLIPWAY_SECURE_COOKIE=true, as the server is reached over HTTPS.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_computer_and_its_network_are_local() {
        for local in [
            "http://127.0.0.1:4000",
            "https://localhost",
            "http://[::1]:4000",
            "http://192.168.1.20:4000",
            "http://slipway.localhost",
        ] {
            assert!(is_local(local), "{local}");
        }
        for public in [
            "https://slipway.example.com",
            "http://0.0.0.0:4000",
            "http://203.0.113.9",
            "https://localhost.example.com",
            "nonsense",
        ] {
            assert!(!is_local(public), "{public}");
        }
    }
}
