//! Plays Claude's part, so that everything around it can be tried out without a key or a bill.
//! It answers what a test told it to, in the form of the real thing, and remembers what it was
//! asked. The same in every app.
#![allow(dead_code)]

use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};

/// In place of a reason for the end: there is none.
const STALLS: &str = "stalls";

#[derive(Default)]
struct Part {
    answers: VecDeque<(StatusCode, Vec<Value>, &'static str)>,
    asked: Vec<Value>,
}

#[derive(Clone, Default)]
pub struct Pretend(Arc<Mutex<Part>>);

impl Pretend {
    /// Starts it, and says where it is.
    pub async fn start() -> (Self, String) {
        let pretend = Self::default();
        let app = Router::new()
            .route("/v1/messages", post(answer))
            .with_state(pretend.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (pretend, address)
    }

    fn next(&self, status: StatusCode, content: Vec<Value>, stop: &'static str) {
        self.0
            .lock()
            .unwrap()
            .answers
            .push_back((status, content, stop));
    }

    /// The next answer is this text.
    pub fn says(&self, text: &str) {
        self.next(
            StatusCode::OK,
            vec![json!({ "type": "text", "text": text })],
            "end_turn",
        );
    }

    /// Next it wants to use these tools.
    pub fn uses(&self, calls: &[(&str, Value)]) {
        let mut content = vec![json!({ "type": "thinking", "thinking": "", "signature": "sig" })];
        for (i, (name, input)) in calls.iter().enumerate() {
            let id = format!(
                "toolu_{}_{i}",
                self.asked().len() + self.0.lock().unwrap().answers.len()
            );
            content.push(json!({ "type": "tool_use", "id": id, "name": name, "input": input }));
        }
        self.next(StatusCode::OK, content, "tool_use");
    }

    /// The next answer begins with this text and then does not go on.
    pub fn stalls(&self, text: &str) {
        self.next(
            StatusCode::OK,
            vec![json!({ "type": "text", "text": text })],
            STALLS,
        );
    }

    /// The next answer is this text, and too long.
    pub fn runs_out(&self, text: &str) {
        self.next(
            StatusCode::OK,
            vec![json!({ "type": "text", "text": text })],
            "max_tokens",
        );
    }

    pub fn declines(&self) {
        self.next(StatusCode::OK, vec![], "refusal");
    }

    pub fn breaks(&self) {
        self.next(StatusCode::UNAUTHORIZED, vec![], "");
    }

    /// Everything it was asked so far.
    pub fn asked(&self) -> Vec<Value> {
        self.0.lock().unwrap().asked.clone()
    }

    /// The parts of the last message it was sent.
    pub fn last(&self) -> Vec<Value> {
        let asked = self.asked();
        let messages = asked.last().expect("it was asked something")["messages"].clone();
        messages.as_array().unwrap().last().unwrap()["content"]
            .as_array()
            .unwrap()
            .clone()
    }
}

async fn answer(State(pretend): State<Pretend>, Json(asked): Json<Value>) -> Response {
    let next = {
        let mut part = pretend.0.lock().unwrap();
        part.asked.push(asked.clone());
        part.answers.pop_front()
    };
    let (status, content, stop) = next.expect("nobody said what to answer");
    if status != StatusCode::OK {
        let error = json!({ "type": "error", "error": { "type": "authentication_error", "message": "no" } });
        return (status, Json(error)).into_response();
    }
    let usage = json!({
        "input_tokens": 100, "output_tokens": 20, "cache_creation_input_tokens": 0,
        "cache_read_input_tokens": 1000,
    });
    let start = json!({ "type": "message_start", "message": {
        "id": "msg_1", "type": "message", "role": "assistant", "model": asked["model"], "content": [],
        "stop_reason": null, "stop_sequence": null, "usage": usage, "container": null,
        "context_management": null, "diagnostics": null, "stop_details": null,
    } });
    let mut events = vec![start];
    for (i, part) in content.iter().enumerate() {
        let (mut empty, mut deltas) = (part.clone(), Vec::new());
        match part["type"].as_str().unwrap() {
            "text" => {
                empty["text"] = "".into();
                // In pieces, as it comes.
                let words = part["text"].as_str().unwrap().split_inclusive(' ');
                deltas.extend(words.map(|word| json!({ "type": "text_delta", "text": word })));
            }
            "tool_use" => {
                empty["input"] = json!({});
                deltas.push(json!({ "type": "input_json_delta", "partial_json": part["input"].to_string() }));
            }
            _ => {
                empty["signature"] = "".into();
                deltas.push(json!({ "type": "signature_delta", "signature": part["signature"] }));
            }
        }
        events.push(json!({ "type": "content_block_start", "index": i, "content_block": empty }));
        events.extend(
            deltas
                .into_iter()
                .map(|delta| json!({ "type": "content_block_delta", "index": i, "delta": delta })),
        );
        events.push(json!({ "type": "content_block_stop", "index": i }));
    }
    let stalls = stop == STALLS;
    if stalls {
        events.pop();
    } else {
        events.push(json!({ "type": "message_delta", "delta": { "stop_reason": stop, "stop_sequence": null }, "usage": usage }));
        events.push(json!({ "type": "message_stop" }));
    }
    let lines: String = events
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect();
    let lines = stream::once(async { Ok::<_, Infallible>(lines) });
    let body = match stalls {
        true => Body::from_stream(lines.chain(stream::pending())),
        false => Body::from_stream(lines),
    };
    ([(header::CONTENT_TYPE, "text/event-stream")], body).into_response()
}

/// The news in a stream that the app sent.
pub fn news(body: &[u8]) -> Vec<Value> {
    let text = String::from_utf8_lossy(body);
    let lines = text.lines().filter_map(|line| line.strip_prefix("data:"));
    lines
        .map(|line| serde_json::from_str(line.trim()).unwrap())
        .collect()
}

/// Everything that was said in it, put together.
pub fn said(news: &[Value]) -> String {
    let texts = news.iter().filter(|one| one["type"] == "text");
    texts.filter_map(|one| one["text"].as_str()).collect()
}
