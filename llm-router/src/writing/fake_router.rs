//! A router and an engine for the tests.
use std::collections::VecDeque;
use std::sync::Mutex;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use crate::writing::router::{ABORT_ID, COMPLETE_ID, FUNCTIONS_ID, Router};

/// The router's lists, then one answer per completion.
pub struct Fake {
    answers: Mutex<VecDeque<Result<Value, Error>>>,
    pub asked: Mutex<Vec<Value>>,
    /// Each with the number of completions asked before it.
    pub aborted: Mutex<Vec<(usize, Value)>>,
    /// Whether it knows the completion it is to end.
    pub ends: bool,
    /// What it doesn't answer, by function id.
    pub down: Vec<&'static str>,
    /// The engine's functions.
    pub functions: Value,
}

impl Fake {
    pub fn new(answers: impl IntoIterator<Item = Result<Value, Error>>) -> Self {
        Self {
            answers: Mutex::new(answers.into_iter().collect()),
            asked: Mutex::default(),
            aborted: Mutex::default(),
            ends: true,
            down: Vec::new(),
            functions: json!([]),
        }
    }

    pub fn asked(&self) -> Vec<String> {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .map(|p| p["model"].as_str().unwrap().to_string())
            .collect()
    }
}

impl Router for Fake {
    async fn call(&self, id: &str, payload: Value, _: u64) -> Result<Value, Error> {
        if id == COMPLETE_ID {
            self.asked.lock().unwrap().push(payload);
            return self.answers.lock().unwrap().pop_front().expect("an answer");
        }
        if id == ABORT_ID {
            let asked = self.asked.lock().unwrap().len();
            self.aborted.lock().unwrap().push((asked, payload));
        }
        if self.down.contains(&id) {
            return Err(remote("function_not_found"));
        }
        if id == ABORT_ID {
            return Ok(json!({ "aborted": self.ends }));
        }
        if id == FUNCTIONS_ID {
            return Ok(json!({ "functions": self.functions }));
        }
        let providers = [
            ("codex", "codex/gpt-6-luna"),
            ("claude", "claude-haiku-5-5"),
        ];
        Ok(json!({
            "providers": providers.map(|(id, model)| json!({ "id": id, "available": true,
                "configured": true, "default_model": model })),
            "models": [
                { "provider": "codex", "id": "codex/gpt-6-luna" },
                { "provider": "claude", "id": "claude-haiku-5-5" },
            ],
        }))
    }
}

pub fn remote(code: &str) -> Error {
    Error::Remote {
        code: code.into(),
        message: "secret text".into(),
        stacktrace: None,
    }
}

pub fn says(text: &str) -> Result<Value, Error> {
    Ok(json!({ "message": {
        "stop_reason": "end",
        "content": [{ "type": "thinking", "text": "{" }, { "type": "text", "text": text }],
    } }))
}

pub fn limit() -> Result<Value, Error> {
    Ok(
        json!({ "message": { "stop_reason": "error", "error_kind": "rate_limited",
        "error_message": "secret text", "content": [] } }),
    )
}
