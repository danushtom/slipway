//! How AI reaches the rest of the app: through its own API, as the person who asked.

use axum::{Router, http::Method};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::mcp::context::Context;
pub use crate::{
    auth::Acting,
    mcp::context::{Answer, Trouble, part},
};

/// Who works through the API: a person themselves, or something that acts for them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Via {
    #[default]
    Person,
    /// The assistant in the app, which asks before it changes anything.
    Assistant,
    /// An AI app that the person connected.
    App,
}

pub struct Door {
    pub context: Context,
}

impl Door {
    pub fn new(api: Router, acting: Acting, base: String) -> Self {
        Self {
            context: Context::new(api, acting, base),
        }
    }

    pub async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Answer<T> {
        let body = body.unwrap_or(&Value::Null);
        self.context.send(method, path, body).await
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Answer<T> {
        self.context.get(path).await
    }
}
