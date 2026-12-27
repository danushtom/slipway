//! Talks to Claude, the model behind the assistant and the help inside pages.

use std::time::Duration;

use anthropic::{
    ApiErrorKind, CallError, Client, StreamError,
    types::beta::messages::{
        BetaCacheControl, BetaEffortLevel, BetaFallbacksParam, BetaJsonOutputFormat,
        BetaMessageParam, BetaOutputConfig, BetaStopReason, BetaTextBlockParam, BetaTool,
        BetaToolInputSchema, MessageCreateParams,
    },
};
use serde_json::Value;

use super::door::Trouble;

/// If a safety check declines a request by mistake, another model may still answer it.
const FALLBACK: &str = "server-side-fallback-2026-07-01";
pub const DEFAULT_MODEL: &str = "claude-opus-5-6";

/// How to reach it, from the settings of the server.
#[derive(Clone)]
pub struct Access {
    pub key: String,
    pub model: String,
    /// Another address than Anthropic's own, for trying things out.
    pub url: Option<String>,
}

pub struct Claude {
    client: Client,
    pub model: String,
}

/// How hard to think.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    Low,
    Medium,
}

pub struct Ask<'a> {
    pub system: &'a str,
    /// Name, description and schema of each tool.
    pub tools: Vec<(String, String, Value)>,
    /// As the API knows them, with role and content.
    pub messages: Vec<Value>,
    pub effort: Effort,
    /// The answer comes as JSON of this schema.
    pub shape: Option<Value>,
    pub most: i64,
}

/// Why an answer ended.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Done,
    /// It wants to use tools first.
    Tools,
    /// It goes on when asked again.
    Paused,
    /// It ran into the limit of its length.
    Cut,
    Declined,
    /// Something else, after which the answer is of no use.
    Unusable,
}

/// Tokens, for the bill.
#[derive(Clone, Copy, Debug, Default)]
pub struct Used {
    pub fresh: i64,
    pub written: i64,
    pub cached: i64,
    pub out: i64,
}

pub struct Said {
    /// Its parts as they have to be sent back.
    pub content: Vec<Value>,
    pub end: End,
    pub used: Used,
}

impl Said {
    pub fn text(&self) -> String {
        let texts = self.content.iter().filter(|part| part["type"] == "text");
        let texts: Vec<&str> = texts.filter_map(|part| part["text"].as_str()).collect();
        texts.join("")
    }

    /// The tools it wants to use: id, name and input of each.
    pub fn calls(&self) -> Vec<(String, String, Value)> {
        let word = |part: &Value, name: &str| part[name].as_str().unwrap_or_default().to_owned();
        let calls = self
            .content
            .iter()
            .filter(|part| part["type"] == "tool_use");
        calls
            .map(|part| (word(part, "id"), word(part, "name"), part["input"].clone()))
            .collect()
    }
}

/// What there is to say when it does not work. The details are for the log.
fn unwell(error: &dyn std::fmt::Display, kind: Option<ApiErrorKind>) -> Trouble {
    tracing::warn!(%error, "the AI did not answer");
    Trouble::from(match kind {
        Some(ApiErrorKind::RateLimit | ApiErrorKind::Overloaded) => {
            "The AI has a lot to do right now. Try again in a minute."
        }
        Some(
            ApiErrorKind::Authentication
            | ApiErrorKind::PermissionDenied
            | ApiErrorKind::PaymentRequired,
        ) => "AI is not set up properly on this server. Whoever runs it finds more in its log.",
        Some(ApiErrorKind::BadRequest) => {
            "The AI could not work with that. Start a new conversation and try again."
        }
        _ => "The AI can't be reached right now. Try again in a minute.",
    })
}

impl Claude {
    pub fn new(access: &Access) -> Result<Self, String> {
        let client = Client::builder()
            .api_key(&access.key)
            .timeout(Duration::from_secs(300));
        let client = match &access.url {
            Some(url) => client.base_url(url),
            None => client,
        };
        Ok(Self {
            client: client.build().map_err(|e| e.to_string())?,
            model: access.model.clone(),
        })
    }

    /// Asks once, and passes the text on while it comes. `heard` says whether anybody is still
    /// listening; if not, it stops.
    pub async fn say(
        &self,
        ask: Ask<'_>,
        mut heard: impl FnMut(&str) -> bool,
    ) -> Result<Said, Trouble> {
        let odd = |error: &dyn std::fmt::Display| {
            tracing::error!(%error, "a request to the AI can't be put together");
            Trouble::from("Something went wrong on the server.")
        };
        let mut messages = Vec::new();
        for message in ask.messages {
            messages.push(BetaMessageParam::try_from(message).map_err(|e| odd(&e))?);
        }
        // The tools and the rules are the same from question to question, and so is the
        // conversation up to here. Read again from the cache they cost a twentieth.
        let system =
            BetaTextBlockParam::new(ask.system).cache_control(BetaCacheControl::ephemeral());
        let effort = match ask.effort {
            Effort::Low => BetaEffortLevel::Low,
            Effort::Medium => BetaEffortLevel::Medium,
        };
        let mut output = BetaOutputConfig::new().effort(effort);
        if let Some(shape) = ask.shape {
            output = output.format(BetaJsonOutputFormat::new(shape));
        }
        let mut params = MessageCreateParams::new(self.model.as_str(), messages, ask.most)
            .system([system])
            .cache_control(BetaCacheControl::ephemeral())
            .output_config(output)
            .add_beta(FALLBACK)
            .fallbacks(BetaFallbacksParam::Default);
        for (name, about, schema) in ask.tools {
            let schema = BetaToolInputSchema::try_from(schema).map_err(|e| odd(&e))?;
            let tool = BetaTool::new(name, schema)
                .description(about)
                .eager_input_streaming(true);
            params = params.add_tool(tool);
        }

        let call = self
            .client
            .beta()
            .messages()
            .create_stream(params)
            .accumulate();
        let mut stream = call.await.map_err(|error| {
            let kind = match &error {
                CallError::Api(error) => Some(error.kind()),
                _ => None,
            };
            unwell(&error, kind)
        })?;
        let broken = |error: StreamError| {
            let kind = match &error {
                StreamError::Event(error) => Some(error.kind()),
                _ => None,
            };
            unwell(&error, kind)
        };
        while let Some(event) = stream.try_next().await.map_err(broken)? {
            // Also while it thinks and has nothing to say yet.
            if !heard(event.text_delta().unwrap_or_default()) {
                return Err("Stopped.".into());
            }
        }
        let message = stream.final_message().await.map_err(broken)?;
        let usage = &message.usage;
        let used = Used {
            fresh: usage.input_tokens,
            written: usage.cache_creation_input_tokens.unwrap_or_default(),
            cached: usage.cache_read_input_tokens.unwrap_or_default(),
            out: usage.output_tokens,
        };
        let end = match message.stop_reason {
            Some(BetaStopReason::EndTurn | BetaStopReason::StopSequence) => End::Done,
            Some(BetaStopReason::ToolUse) => End::Tools,
            Some(BetaStopReason::PauseTurn) => End::Paused,
            Some(BetaStopReason::MaxTokens | BetaStopReason::ModelContextWindowExceeded) => {
                End::Cut
            }
            Some(BetaStopReason::Refusal) => End::Declined,
            _ => End::Unusable,
        };
        let content = serde_json::to_value(&message).map_err(|e| odd(&e))?;
        let content = content["content"].as_array().cloned().unwrap_or_default();
        Ok(Said {
            content: sendable(content),
            end,
            used,
        })
    }
}

/// An answer as it may go back into the conversation: without empty texts, and without what a
/// model that declined had thought and wanted to do before another one took over.
fn sendable(content: Vec<Value>) -> Vec<Value> {
    let taken_over = content.iter().rposition(|part| part["type"] == "fallback");
    let parts = content.into_iter().enumerate().filter(|(i, part)| {
        let kind = part["type"].as_str().unwrap_or_default();
        let from_the_first = taken_over.is_some_and(|at| *i < at);
        let private = matches!(kind, "thinking" | "redacted_thinking" | "tool_use");
        let empty = kind == "text" && part["text"].as_str().is_none_or(str::is_empty);
        !(empty || from_the_first && private)
    });
    parts.map(|(_, part)| part).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_what_may_go_back_is_kept() {
        let text = |text: &str| json!({ "type": "text", "text": text });
        let call = |id: &str| json!({ "type": "tool_use", "id": id, "name": "x", "input": {} });
        let thought = json!({ "type": "thinking", "thinking": "", "signature": "s" });
        let plain = vec![thought.clone(), text(""), text("Hello"), call("a")];
        assert_eq!(sendable(plain), [thought.clone(), text("Hello"), call("a")]);
        let fallback = json!({ "type": "fallback" });
        let handed_on = vec![
            thought.clone(),
            call("a"),
            fallback.clone(),
            thought.clone(),
            call("b"),
        ];
        assert_eq!(sendable(handed_on), [fallback, thought, call("b")]);
    }
}
