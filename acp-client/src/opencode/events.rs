//! Live OpenCode events as ACP updates. Text ends with a snapshot, tools
//! start with their name and get their input in a later event.
use super::acp::Refusal;
use super::server;
use crate::codex::items::{call, chunk, ended, text};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Items {
    text: HashMap<(String, u64, bool), String>,
    tools: HashMap<String, String>,
}

pub(super) fn kind(action: &str) -> &'static str {
    match action {
        "edit" | "write" | "apply_patch" => "edit",
        "bash" | "execute" | "shell" => "execute",
        "read" => "read",
        "glob" | "grep" | "websearch" => "search",
        "webfetch" => "fetch",
        _ => "other",
    }
}

pub(super) fn end(reason: &str) -> Value {
    json!({"sessionUpdate":"state_update","state":"idle","stopReason":reason})
}

pub(super) fn failed(error: Refusal) -> Value {
    let mut idle = end("error");
    idle["error"] = json!({"code":error.code,"message":error.message});
    idle
}

pub(super) fn terminal(event: &str, data: &Value) -> Option<Value> {
    match event {
        "session.execution.succeeded" => Some(end("end_turn")),
        "session.execution.interrupted" => Some(end("cancelled")),
        "session.execution.failed" => Some(failed(server::error(data["error"]["status"].as_u64()))),
        _ => None,
    }
}

impl Items {
    pub(super) fn check_size(&self) -> Result<(), Refusal> {
        if self.tools.len() > 256 || self.text.len() > 256 {
            return Err(super::acp::too_much());
        }
        Ok(())
    }

    pub(super) fn updates(&mut self, event: &str, data: &Value, window: Option<u64>) -> Vec<Value> {
        let update = match event {
            "session.text.delta"
            | "session.text.ended"
            | "session.reasoning.delta"
            | "session.reasoning.ended" => self.words(event, data),
            "session.tool.input.started"
            | "session.tool.called"
            | "session.tool.progress"
            | "session.tool.success"
            | "session.tool.failed" => self.tool(event, data),
            "session.step.ended" => return usage(data, window),
            "session.compaction.ended" | "session.compaction.failed" => {
                let ok = event == "session.compaction.ended";
                let mut updates = usage(data, window);
                updates.push(json!({"sessionUpdate":"compaction_update",
                    "compactionId":data["inputID"].as_str().unwrap_or("compact"),
                    "status":if ok {"completed"} else {"failed"}}));
                return updates;
            }
            "session.renamed" => {
                Some(json!({"sessionUpdate":"session_info_update","title":data["title"]}))
            }
            "session.retry.scheduled" => {
                let title = match data["error"]["status"].as_u64() {
                    Some(429) => "OpenCode reached a rate limit and will retry.",
                    _ => "OpenCode will retry the request.",
                };
                Some(json!({"sessionUpdate":"notice","severity":"warning","title":title}))
            }
            _ => None,
        };
        update.into_iter().collect()
    }

    fn words(&mut self, event: &str, data: &Value) -> Option<Value> {
        let thinking = event.starts_with("session.reasoning.");
        let message = data["assistantMessageID"].as_str()?;
        let key = (message.into(), data["ordinal"].as_u64()?, thinking);
        let text = if let Some(delta) = data["delta"].as_str() {
            self.text.entry(key).or_default().push_str(delta);
            delta
        } else {
            let sent = self.text.remove(&key).unwrap_or_default();
            data["text"].as_str()?.strip_prefix(&sent)?
        };
        if text.is_empty() {
            return None;
        }
        let kind = if thinking {
            "agent_thought_chunk"
        } else {
            "agent_message_chunk"
        };
        Some(chunk(kind, message, text))
    }

    fn tool(&mut self, event: &str, data: &Value) -> Option<Value> {
        let id = data["id"].as_str()?;
        if event == "session.tool.input.started" {
            self.tools.insert(id.into(), data["name"].as_str()?.into());
            return None;
        }
        let done = matches!(event, "session.tool.success" | "session.tool.failed");
        let name = self.tools.get(id).map_or("Tool", String::as_str);
        let mut update = call(id, name, kind(name), data["input"].clone());
        if event == "session.tool.called"
            && name == "todowrite"
            && let Some(entries) = data["input"]["todos"].as_array()
        {
            return Some(
                json!({"sessionUpdate":"plan_update","plan":{"type":"items","entries":entries}}),
            );
        }
        let visible = !matches!(name, "question" | "subagent" | "todowrite");
        if done {
            self.tools.remove(id);
        }
        if !visible {
            return None;
        }
        if event == "session.tool.called" {
            if let Some(path) = data["input"]["filePath"].as_str() {
                update["locations"] = json!([{"path":path}]);
            }
            return Some(update);
        }
        let mut content = Vec::new();

        for item in data["content"].as_array().into_iter().flatten() {
            if let Some(words) = item["text"].as_str() {
                content.push(text(words));
            }
        }
        if content.is_empty()
            && let Some(output) = data["metadata"]["output"].as_str()
        {
            content.push(text(output));
        }
        for file in data["metadata"]["files"].as_array().into_iter().flatten() {
            if let Some(path) = file["file"].as_str() {
                content.push(json!({"type":"diff","path":path}));
            }
            if let Some(patch) = file["patch"].as_str() {
                content.push(text(patch));
            }
        }
        if done {
            let failed = event == "session.tool.failed";
            if failed && content.is_empty() {
                content.push(text("OpenCode could not complete this tool call."));
            }
            return Some(ended(id, failed, content));
        } else if content.is_empty() {
            return None;
        }
        Some(json!({"sessionUpdate":"tool_call_update","toolCallId":id,"content":content}))
    }
}

fn usage(data: &Value, window: Option<u64>) -> Vec<Value> {
    let t = &data["tokens"];
    if !t.is_object() {
        return Vec::new();
    }
    let n = |value: &Value| value.as_u64().unwrap_or_default();
    let read = n(&t["cache"]["read"]);
    let write = n(&t["cache"]["write"]);
    let input = n(&t["input"]).saturating_add(read).saturating_add(write);
    let output = n(&t["output"]).saturating_add(n(&t["reasoning"]));
    let total = input.saturating_add(output);
    let mut counts = json!({"totalTokens":total,"inputTokens":input,"outputTokens":output,
        "cachedReadTokens":read,"cachedWriteTokens":write,"thoughtTokens":t["reasoning"]});
    let mut context = json!({"sessionUpdate":"usage_update","used":total,"size":window});
    if let Some(cost) = data["cost"].as_f64() {
        let amount = json!({"amount":cost,"currency":"USD"});
        counts["cost"] = amount.clone();
        context["cost"] = amount;
    }
    vec![
        json!({"sessionUpdate":"token_usage","usage":counts}),
        context,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No tool or text end may ever arrive. Do not keep every start.
    #[test]
    fn unfinished_tools_and_text_are_bounded() {
        for event in ["session.tool.input.started", "session.text.delta"] {
            let mut items = Items::default();
            for i in 0..257 {
                let data = json!({"id":i.to_string(),"name":"shell","assistantMessageID":"m","ordinal":i,"delta":"a"});
                items.updates(event, &data, None);
            }
            assert!(items.check_size().is_err());
        }
    }

    /// Prevents counting reasoning or a cache hit twice and inventing a
    /// cost when the model didn't name one.
    #[test]
    fn one_step_of_usage_includes_only_its_own_cost() {
        let mut data =
            json!({"tokens":{"input":10,"output":3,"reasoning":1,"cache":{"read":6,"write":2}}});
        let without = usage(&data, Some(5000));
        assert_eq!(without[0]["usage"]["totalTokens"], 22);
        assert_eq!(without[1]["used"], 22);
        assert!(without[1].get("cost").is_none());
        data["cost"] = json!(0.125);
        assert_eq!(
            usage(&data, None)[0]["usage"]["cost"],
            json!({"amount":0.125,"currency":"USD"})
        );
    }
}
