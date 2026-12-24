use std::{env, path::PathBuf};

pub struct Config {
    pub mongo_uri: String,
    pub db_name: String,
    pub addr: String,
    pub web_dir: PathBuf,
    /// Send the session cookie over HTTPS only. Turn on for any non-local deployment.
    pub secure_cookie: bool,
    /// Let owners switch plan themselves, without paying. Turn off on a public server.
    pub plan_changes: bool,
}

impl Config {
    pub fn from_env() -> Self {
        let var = |name: &str, default: &str| env::var(name).unwrap_or_else(|_| default.into());
        Self {
            mongo_uri: var("SLIPWAY_MONGO_URI", "mongodb://127.0.0.1:27017"),
            db_name: var("SLIPWAY_DB", "slipway"),
            addr: var("SLIPWAY_ADDR", "127.0.0.1:4000"),
            web_dir: var("SLIPWAY_WEB_DIR", "web/dist").into(),
            secure_cookie: var("SLIPWAY_SECURE_COOKIE", "false") == "true",
            plan_changes: var("SLIPWAY_PLAN_CHANGES", "open") == "open",
        }
    }
}
