//! The `state` worker as its `src/functions.rs` answers this worker.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::store::State;

/// The most the engine takes in one message.
const LONGEST_MESSAGE: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub struct FakeState {
    pub down: AtomicBool,
    /// Older than `state::claim-namespace`.
    pub old: AtomicBool,
    pub refuses: AtomicBool,
    claimed: AtomicBool,
    pub watches: Mutex<BTreeMap<String, Value>>,
    pub ids: Mutex<BTreeMap<String, Value>>,
    asked: Mutex<Vec<String>>,
}

impl FakeState {
    /// The functions called since this was asked last.
    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }

    /// It starts again without what was written, and with the claim or not.
    pub fn loses_the_records(&self, keeps_the_claim: bool) {
        self.claimed.fetch_and(keeps_the_claim, SeqCst);
        self.watches.lock().unwrap().clear();
        self.ids.lock().unwrap().clear();
    }

    fn claim(&self, payload: &Value) -> Result<Value, Error> {
        let scopes = json!(["web_page_watches", "web_page_watch_ids"]);
        assert_eq!(
            payload,
            &json!({ "functions_prefix": "web", "scopes": scopes })
        );
        if self.refuses.load(SeqCst) {
            return Err(refusal("FORBIDDEN: worker `web-2` may not claim `web`"));
        }
        let claimed = !self.claimed.swap(true, SeqCst);
        Ok(json!({ "claimed": claimed, "scopes": scopes }))
    }

    fn answer(&self, function_id: &str, payload: &Value) -> Result<Value, Error> {
        if self.down.load(SeqCst) {
            return Err(absent());
        }
        if function_id == "state::claim-namespace" && !self.old.load(SeqCst) {
            return self.claim(payload);
        }
        if !self.claimed.load(SeqCst) {
            return Err(absent());
        }
        let mut records = match payload["scope"].as_str() {
            Some("web_page_watches") => self.watches.lock().unwrap(),
            Some("web_page_watch_ids") => self.ids.lock().unwrap(),
            other => return Err(refusal(&format!("INVALID_SCOPE: {other:?}"))),
        };
        let key = payload["key"].as_str().unwrap_or_default();
        let there = records.get(key).cloned().unwrap_or_default();
        match function_id {
            "web::state::list" => Ok(records.values().cloned().collect()),
            "web::state::get" => Ok(there),
            "web::state::compare-and-set" => {
                let durable = payload["durable"] == true;
                if payload.get("expected").cloned().unwrap_or_default() != there {
                    let answer = json!({ "swapped": false, "current": there, "durable": durable });
                    return Ok(answer);
                }
                match &payload["value"] {
                    Value::Null => records.remove(key),
                    value => records.insert(key.to_string(), value.clone()),
                };
                Ok(json!({ "swapped": true, "durable": durable }))
            }
            _ => Err(absent()),
        }
    }
}

impl State for Arc<FakeState> {
    async fn ask(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        self.asked.lock().unwrap().push(function_id.to_string());
        let answer = self.answer(function_id, &payload)?;
        for message in [&payload, &answer] {
            let bytes = serde_json::to_vec(message).unwrap().len();
            assert!(bytes < LONGEST_MESSAGE, "{function_id}: {bytes}");
        }
        Ok(answer)
    }
}

fn absent() -> Error {
    Error::Remote {
        code: "function_not_found".into(),
        message: "not found".into(),
        stacktrace: None,
    }
}

/// An error of `state`'s own, as the caller receives it.
fn refusal(why: &str) -> Error {
    Error::Remote {
        code: "invocation_failed".into(),
        message: format!("handler error: {why}"),
        stacktrace: None,
    }
}
