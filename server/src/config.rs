use std::{env, path::PathBuf};

use crate::{
    ai::claude::{Access, DEFAULT_MODEL},
    legal::{BUILT_IN, Operator, is_local},
};

pub struct Config {
    pub mongo_uri: String,
    pub db_name: String,
    pub addr: String,
    pub web_dir: PathBuf,
    /// Where repositories are kept. In a container this should be a volume. Each database has
    /// a folder of its own in there, so trying one out never touches the files of another.
    pub data_dir: PathBuf,
    /// Address people use for this server, for links in emails and for single sign-on.
    pub base_url: String,
    /// How to send email, such as "smtps://name:password@mail.example.com". Without it none
    /// is sent.
    pub smtp_url: Option<String>,
    pub mail_from: String,
    /// Whether anyone can make an account, or only people who were invited.
    pub open_sign_up: bool,
    /// Whether people can sign in with a password.
    pub passwords: bool,
    pub sso: Option<SsoConfig>,
    /// Requests one person may make in 15 minutes.
    pub rate_limit: u32,
    /// Whether webhooks may call addresses in the server's own network.
    pub private_hooks: bool,
    /// The key that secrets are encrypted with, as 64 hexadecimal digits. Without it, one is
    /// made and kept in the data folder.
    pub secret_key: Option<String>,
    /// Whether a reverse proxy stands in front and says where requests came from. Without
    /// one this must stay off, as anyone could then claim to be somewhere else.
    pub behind_proxy: bool,
    /// Send the session cookie over HTTPS only. Turn on for any non-local deployment.
    pub secure_cookie: bool,
    /// Let owners switch plan themselves, without paying. Turn off on a public server.
    pub plan_changes: bool,
    /// Who runs the server. Needed for terms and a privacy policy.
    pub operator: Option<Operator>,
    /// How to reach the AI. Without it there is no assistant.
    pub ai: Option<Access>,
}

/// Another service that people can sign in with.
#[derive(Clone)]
pub struct SsoConfig {
    /// What the button says after "Continue with".
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    /// Believes email addresses the service does not mark as verified. Only right for a
    /// service that is under the same control as this server.
    pub trust_email: bool,
}

impl Config {
    pub fn from_env() -> Self {
        let var = |name: &str, default: &str| env::var(name).unwrap_or_else(|_| default.into());
        let given = |name: &str| env::var(name).ok().filter(|value| !value.is_empty());
        let db_name = var("SLIPWAY_DB", "slipway");
        let addr = var("SLIPWAY_ADDR", "127.0.0.1:4000");
        let base_url = given("SLIPWAY_URL")
            .unwrap_or_else(|| format!("http://{addr}"))
            .trim_end_matches('/')
            .to_owned();
        // On one's own computer everything is open. Anywhere else that has to be said.
        let by_default = if is_local(&base_url) {
            "open"
        } else {
            "closed"
        };
        let encrypted = base_url.starts_with("https://").to_string();
        // Naming any of these means that the operator wants to be named.
        let operator = ["NAME", "ADDRESS", "EMAIL", "COUNTRY"]
            .iter()
            .any(|part| given(&format!("SLIPWAY_LEGAL_{part}")).is_some());
        Self {
            mongo_uri: var("SLIPWAY_MONGO_URI", "mongodb://127.0.0.1:27017"),
            web_dir: var("SLIPWAY_WEB_DIR", "web/dist").into(),
            data_dir: PathBuf::from(var("SLIPWAY_DATA_DIR", "data")).join(&db_name),
            db_name,
            base_url,
            addr,
            smtp_url: given("SLIPWAY_SMTP_URL"),
            mail_from: var("SLIPWAY_MAIL_FROM", ""),
            open_sign_up: var("SLIPWAY_SIGN_UP", by_default) == "open",
            passwords: var("SLIPWAY_PASSWORDS", "on") == "on",
            sso: given("SLIPWAY_SSO_ISSUER").map(|issuer| SsoConfig {
                name: var("SLIPWAY_SSO_NAME", "single sign-on"),
                issuer,
                client_id: var("SLIPWAY_SSO_CLIENT_ID", ""),
                client_secret: var("SLIPWAY_SSO_CLIENT_SECRET", ""),
                trust_email: var("SLIPWAY_SSO_TRUST_EMAIL", "false") == "true",
            }),
            rate_limit: var("SLIPWAY_RATE_LIMIT", "10000").parse().unwrap_or(10_000),
            private_hooks: var("SLIPWAY_PRIVATE_HOOKS", "false") == "true",
            secret_key: given("SLIPWAY_SECRET_KEY"),
            behind_proxy: var("SLIPWAY_BEHIND_PROXY", "false") == "true",
            secure_cookie: var("SLIPWAY_SECURE_COOKIE", &encrypted) == "true",
            plan_changes: var("SLIPWAY_PLAN_CHANGES", by_default) == "open",
            operator: operator.then(|| Operator {
                name: var("SLIPWAY_LEGAL_NAME", ""),
                address: var("SLIPWAY_LEGAL_ADDRESS", ""),
                email: var("SLIPWAY_LEGAL_EMAIL", ""),
                country: var("SLIPWAY_LEGAL_COUNTRY", ""),
                officer: given("SLIPWAY_LEGAL_OFFICER"),
                helpers: given("SLIPWAY_LEGAL_HELPERS"),
                backups: given("SLIPWAY_BACKUPS").unwrap_or_else(|| "14".into()),
                date: given("SLIPWAY_LEGAL_DATE").unwrap_or_else(|| BUILT_IN.into()),
                folder: given("SLIPWAY_LEGAL_DIR").map(PathBuf::from),
            }),
            ai: given("SLIPWAY_AI_KEY").map(|key| Access {
                key,
                model: var("SLIPWAY_AI_MODEL", DEFAULT_MODEL),
                url: given("SLIPWAY_AI_URL"),
            }),
        }
    }
}
