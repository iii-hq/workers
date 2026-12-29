//! The `state` worker as its `src/functions.rs` answers this worker about the
//! namespace of its own.

use std::collections::BTreeMap;

use serde_json::{Value, json};

pub const CLAIM: &str = "state::claim-namespace";
pub const LIST: &str = "slack::state::list";
pub const WRITE: &str = "slack::state::compare-and-set";
const SCOPE: &str = "slack_message_watches";

/// An error's code and its message.
pub type Refusal = (&'static str, String);

#[derive(Default)]
pub struct State {
    /// Older than `state::claim-namespace`.
    pub old: bool,
    pub refuses: bool,
    pub claimed: bool,
    pub stored: BTreeMap<String, Value>,
    /// Every function called.
    pub asked: Vec<String>,
}

impl State {
    /// The functions called since this was asked last.
    pub fn asked(&mut self) -> Vec<String> {
        std::mem::take(&mut self.asked)
    }

    pub fn answer(&mut self, function: &str, request: &Value) -> Result<Value, Refusal> {
        self.asked.push(function.to_string());
        if function == CLAIM && !self.old {
            return self.claim(request);
        }
        // `state` has the two functions once their scope is claimed.
        if self.old || !self.claimed || ![LIST, WRITE].contains(&function) {
            return Err(("function_not_found", format!("{function} not found")));
        }
        if request["scope"] != SCOPE {
            let why = format!("INVALID_SCOPE: {} is not of `slack`", request["scope"]);
            return Err(("invocation_failed", why));
        }
        if function == LIST {
            return Ok(self.stored.values().cloned().collect());
        }
        let key = request["key"].as_str().unwrap_or_default();
        let there = self.stored.get(key).cloned().unwrap_or_default();
        if request.get("expected").cloned().unwrap_or_default() != there {
            return Ok(json!({ "swapped": false, "current": there, "durable": false }));
        }
        match &request["value"] {
            Value::Null => self.stored.remove(key),
            value => self.stored.insert(key.to_string(), value.clone()),
        };
        Ok(json!({ "swapped": true, "durable": false }))
    }

    fn claim(&mut self, request: &Value) -> Result<Value, Refusal> {
        let ours = request["functions_prefix"] == "slack" && request["scopes"] == json!([SCOPE]);
        if self.refuses || !ours {
            let why = "FORBIDDEN: worker `slack-2` may not claim `slack`";
            return Err(("invocation_failed", why.to_string()));
        }
        let claimed = !std::mem::replace(&mut self.claimed, true);
        Ok(json!({ "claimed": claimed, "scopes": [SCOPE] }))
    }
}
