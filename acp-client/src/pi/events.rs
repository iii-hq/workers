//! Pi streams the assistant's words a piece at a time but a tool's output
//! as a whole window. Final messages also carry the text already shown.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

const MAX_PATHS: usize = 256;

#[derive(Default)]
pub(super) struct Events {
    streamed: HashSet<u64>,
    paths: HashMap<String, String>,
    message: u64,
    pub failure: Option<String>,
    pub overflow: bool,
    pub aborted: bool,
    usage: Usage,
}

#[derive(Default)]
struct Usage {
    tokens: Option<u64>,
    dollars: Option<f64>,
}

impl Usage {
    fn count(&mut self, usage: &Value, window: Option<u64>) -> Vec<Value> {
        let mut out = vec![];
        let mut counts = json!({});
        if let Some(cost) = usage["cost"]["total"].as_f64() {
            *self.dollars.get_or_insert(0.0) += cost;
            counts["cost"] = json!({"amount": cost, "currency": "USD"});
        }
        for (pi, acp) in [
            ("input", "inputTokens"),
            ("output", "outputTokens"),
            ("cacheRead", "cachedReadTokens"),
            ("cacheWrite", "cachedWriteTokens"),
            ("totalTokens", "totalTokens"),
        ] {
            if let Some(n) = usage[pi].as_u64() {
                counts[acp] = json!(n);
            }
        }
        if counts != json!({}) {
            out.push(json!({"sessionUpdate": "token_usage", "usage": counts}));
        }
        if let Some(used) = usage["totalTokens"].as_u64() {
            self.tokens = Some(self.tokens.unwrap_or_default().saturating_add(used));
            if let Some(size) = window {
                out.push(json!({"sessionUpdate": "usage_update", "used": used, "size": size}));
            }
        }
        out
    }

    fn notice(&self) -> Option<Value> {
        let mut parts = vec![];
        if let Some(tokens) = self.tokens {
            parts.push(format!("{tokens} tokens"));
        }
        if let Some(cost) = self.dollars {
            parts.push(format!("USD {cost:.6}"));
        }
        (!parts.is_empty()).then(|| {
            json!({"sessionUpdate": "notice", "severity": "info",
            "title": format!("pi used {} this turn.", parts.join(", "))})
        })
    }
}

impl Events {
    pub fn finish(&self) -> Option<Value> {
        self.usage.notice()
    }

    pub fn read(&mut self, event: &Value, window: Option<u64>) -> Vec<Value> {
        let message = &event["message"];
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => {
                self.message += 1;
                self.streamed.clear();
                if message["role"] == "user" {
                    let text = message["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    return vec![chunk("user_message_chunk", self.message, &text)];
                }
                vec![]
            }
            "message_update" => {
                let part = &event["assistantMessageEvent"];
                let kind = match part["type"].as_str() {
                    Some("text_delta") => "agent_message_chunk",
                    Some("thinking_delta") => "agent_thought_chunk",
                    _ => return vec![],
                };
                let Some(text) = part["delta"].as_str().filter(|t| !t.is_empty()) else {
                    return vec![];
                };
                self.streamed
                    .insert(part["contentIndex"].as_u64().unwrap_or_default());
                vec![chunk(kind, self.message, text)]
            }
            "message_end" if message["role"] == "assistant" => self.assistant(message, window),
            "tool_execution_start" => {
                let args = &event["args"];
                let name = event["toolName"].as_str().unwrap_or("Tool");
                let kind = match name {
                    "bash" => "execute",
                    "read" => "read",
                    "edit" | "write" => "edit",
                    "ls" | "grep" | "find" => "search",
                    _ => "other",
                };
                let id = &event["toolCallId"];
                let title = args["command"].as_str().unwrap_or(name);
                let mut call = json!({"sessionUpdate": "tool_call_update", "toolCallId": id,
                    "title": title, "kind": kind, "rawInput": args, "status": "in_progress"});
                if let (Some(id), Some(path)) = (id.as_str(), args["path"].as_str()) {
                    if self.paths.len() >= MAX_PATHS && !self.paths.contains_key(id) {
                        self.overflow = true;
                        return vec![];
                    }
                    self.paths.insert(id.into(), path.into());
                    call["locations"] = json!([{"path": path}]);
                }
                vec![call]
            }
            "tool_execution_update" => vec![self.output(event, false)],
            "tool_execution_end" => vec![self.output(event, true)],
            "extension_error" => vec![json!({"sessionUpdate": "notice", "severity": "error",
                "title": "A pi extension failed", "description": event["error"]})],
            "auto_retry_start" => vec![json!({"sessionUpdate": "notice", "severity": "warning",
                "title": "pi is trying again", "description": event["errorMessage"]})],
            "auto_retry_end" if event["success"] == false => {
                if let Some(error) = event["finalError"].as_str() {
                    self.failure = Some(error.into());
                }
                vec![]
            }
            _ => vec![],
        }
    }

    fn assistant(&mut self, message: &Value, window: Option<u64>) -> Vec<Value> {
        // A successful retry replaces a failed attempt.
        self.failure = (message["stopReason"] == "error").then(|| {
            message["errorMessage"]
                .as_str()
                .unwrap_or("pi could not finish this turn.")
                .into()
        });
        self.aborted = message["stopReason"] == "aborted";
        let mut out = vec![];
        for (i, block) in message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if self.streamed.contains(&(i as u64)) {
                continue;
            }
            let (kind, text) = match block["type"].as_str() {
                Some("text") => ("agent_message_chunk", &block["text"]),
                Some("thinking") => ("agent_thought_chunk", &block["thinking"]),
                _ => continue,
            };
            if let Some(text) = text.as_str().filter(|t| !t.is_empty()) {
                out.push(chunk(kind, self.message, text));
            }
        }
        self.streamed.clear();
        out.extend(self.usage.count(&message["usage"], window));
        out
    }

    fn output(&mut self, event: &Value, done: bool) -> Value {
        let id = &event["toolCallId"];
        let (result, status) = if done {
            let failed = event["isError"] == true;
            (
                &event["result"],
                if failed { "failed" } else { "completed" },
            )
        } else {
            (&event["partialResult"], "in_progress")
        };
        let mut update =
            json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status});
        let mut content = vec![];
        for part in result["content"].as_array().into_iter().flatten() {
            match part["type"].as_str() {
                Some("text") => {
                    if let Some(text) = part["text"].as_str().filter(|s| !s.is_empty()) {
                        content.push(text_block(&crate::wire::shown(text)));
                    }
                }
                Some("image") => content.push(json!({"type": "content", "content": part})),
                _ => {}
            }
        }
        if done {
            let path = id.as_str().and_then(|id| self.paths.remove(id));
            if let Some(diff) = result["details"]["diff"].as_str() {
                if let Some(path) = path {
                    content.push(json!({"type": "diff", "changes": [{"path": path}]}));
                }
                content.push(text_block(diff));
            }
        }
        if !content.is_empty() {
            update["content"] = Value::Array(content);
        }
        update
    }
}

fn text_block(text: &str) -> Value {
    json!({"type": "content", "content": {"type": "text", "text": text}})
}

fn chunk(kind: &str, message: u64, text: &str) -> Value {
    json!({"sessionUpdate": kind, "messageId": message.to_string(),
        "content": {"type": "text", "text": text}})
}

/// Some providers return an HTTP status and a JSON body. Show the
/// provider's sentence, and keep a bare status intelligible too.
pub(super) fn error(why: &str) -> Value {
    let why = why.trim();
    let body = why
        .find('{')
        .and_then(|at| serde_json::from_str::<Value>(&why[at..]).ok());
    let message = body
        .as_ref()
        .and_then(|value| {
            value["error"]["message"]
                .as_str()
                .or_else(|| value["message"].as_str())
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(why);
    let lower = why.to_ascii_lowercase();
    let contains = |words: &[&str]| words.iter().any(|word| lower.contains(*word));
    let code = if contains(&[
        "no api key",
        "not signed in",
        "no signed-in provider",
        "authentication required",
    ]) {
        -32000
    } else if contains(&[
        "quota",
        "usage limit",
        "rate limit",
        "too many requests",
        "429",
    ]) {
        -32003
    } else {
        -32603
    };
    let message = match message {
        "" => "pi could not finish this turn.",
        "429" | "HTTP 429" => "The provider's request limit was reached. Try again later.",
        other => other,
    };
    let message = crate::permission::single_line(message, crate::elicitation::MAX_WHY_CHARS);
    json!({"code": code, "message": message})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Completed tools release their place. A missing end must not let
    /// the remembered paths grow for the rest of the turn.
    #[test]
    fn the_number_of_unfinished_tools_is_limited() {
        let mut events = Events::default();
        let begin = |i: usize| json!({"type":"tool_execution_start", "toolCallId":i.to_string(),"args":{"path":"file"}});
        for i in 0..MAX_PATHS {
            events.read(&begin(i), None);
        }
        events.read(&json!({"type":"tool_execution_end","toolCallId":"0"}), None);
        events.read(&begin(MAX_PATHS), None);
        assert!(!events.overflow);
        events.read(&begin(MAX_PATHS + 1), None);
        assert!(events.overflow);
        assert_eq!(events.paths.len(), MAX_PATHS);
    }

    /// An unfamiliar provider's reply gets the same limit as a known error.
    #[test]
    fn an_error_is_one_short_line() {
        let long = format!("  please\ntry\t{} ", "é".repeat(1000));
        for text in [long.clone(), json!({"error":{"message":long}}).to_string()] {
            let reply = error(&text);
            let why = reply["message"].as_str().unwrap();
            assert!(why.starts_with("please try é"));
            assert_eq!(why.chars().count(), crate::elicitation::MAX_WHY_CHARS);
        }
    }
}
