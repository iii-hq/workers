//! Sub-agents an agent shows only as a tool call. ACP's sub-agents
//! capability is young: OpenCode, say, runs a sub-agent in its `task` tool
//! and reports nothing but that call. Its input names the sub-agent and
//! gives its task, and its result is the reply, which is what a card and a
//! session of its own need: the call is read here as the updates an agent
//! with the capability sends, and [`crate::subagents`] does the rest. What
//! the sub-agent does meanwhile is not told, so its transcript holds its
//! task and its reply.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::transcript::content_lines;

/// How an update of the conversation's own session goes on.
#[derive(Debug, PartialEq)]
pub enum Read {
    /// No sub-agent's: to be written as any other, as it is here.
    Other(Value),
    /// Nothing to show for it.
    Nothing,
    /// A sub-agent's: what `Subagents::conversation` takes instead of it.
    Subagent(Vec<Value>),
}

enum Call {
    /// Its input has not come, so what it is for is not known yet.
    Held(Value),
    /// The sub-agent it runs, and whether it ended.
    Subagent { child: String, done: bool },
}

/// The tool calls that run a sub-agent, by their id.
#[derive(Default)]
pub struct Launches {
    calls: HashMap<String, Call>,
}

struct Launch {
    name: String,
    agent: String,
    task: String,
}

impl Launches {
    /// Reads one update. `known` is a call already written as an ordinary
    /// one, which stays one; `scope` keeps the ids of an agent that numbers
    /// its calls anew each turn apart; `cancelled` is a turn being stopped,
    /// whose calls end as stopped and not as failed.
    pub fn read(&mut self, update: Value, known: bool, scope: &str, cancelled: bool) -> Read {
        let kind = update.get("sessionUpdate").and_then(Value::as_str);
        let id = update.get("toolCallId").and_then(Value::as_str);
        let (Some("tool_call" | "tool_call_update"), Some(id), false) = (kind, id, known) else {
            return Read::Other(update);
        };
        let id = id.to_string();
        let mut out = Vec::new();
        let (child, whole) = match self.calls.remove(&id) {
            Some(Call::Subagent { child, done }) => {
                if done {
                    self.calls.insert(id, Call::Subagent { child, done });
                    return Read::Nothing;
                }
                (child, update)
            }
            held => {
                let whole = match held {
                    Some(Call::Held(first)) => merged(first, update),
                    _ => update,
                };
                let Some(launch) = launch(&whole) else {
                    if waits_for_input(&whole) {
                        self.calls.insert(id, Call::Held(whole));
                        return Read::Nothing;
                    }
                    return Read::Other(whole);
                };
                let child = format!("call:{scope}:{id}");
                out.push(json!({
                    "sessionUpdate": "subagent_update", "sessionId": child, "title": launch.name,
                    "description": launch.agent, "state": {"state": "running"},
                }));
                out.push(json!({
                    "sessionUpdate": "session_message", "messageId": format!("{child}:task"),
                    "recipientSessionId": child, "content": [{"type": "text", "text": launch.task}],
                }));
                (child, whole)
            }
        };
        let status = whole.get("status").and_then(Value::as_str);
        let done = matches!(status, Some("completed" | "failed"));
        if done {
            let text = reply(&whole);
            let failed = status == Some("failed");
            if !failed && !text.is_empty() {
                out.push(json!({
                    "sessionUpdate": "session_message", "messageId": format!("{child}:reply"),
                    "senderSessionId": child, "content": [{"type": "text", "text": text}],
                }));
            }
            out.push(match (failed, cancelled) {
                (false, _) => idle(&child, json!({"stopReason": "end_turn"})),
                (true, true) => idle(&child, json!({"stopReason": "cancelled"})),
                (true, false) => idle(
                    &child,
                    json!({"stopReason": "error", "error": {"message": text}}),
                ),
            });
        }
        self.calls.insert(id, Call::Subagent { child, done });
        Read::Subagent(out)
    }

    /// The turn is over. A call whose input never came shows nothing, and
    /// when the turn was `cancelled` its sub-agents were stopped with it:
    /// the updates that say so. The next turn may use the ids of ended calls
    /// again.
    pub fn end_turn(&mut self, cancelled: bool) -> Vec<Value> {
        let mut out = Vec::new();
        self.calls.retain(|_, call| match call {
            Call::Subagent { child, done: false } => {
                if cancelled {
                    out.push(idle(child, json!({"stopReason": "cancelled"})));
                }
                !cancelled
            }
            Call::Subagent { .. } | Call::Held(_) => false,
        });
        out
    }
}

fn idle(child: &str, mut state: Value) -> Value {
    state["state"] = json!("idle");
    json!({"sessionUpdate": "subagent_update", "sessionId": child, "state": state})
}

/// `first` with what `update` says anew, as one `tool_call`.
fn merged(mut first: Value, update: Value) -> Value {
    if let (Some(first), Value::Object(update)) = (first.as_object_mut(), update) {
        for (key, value) in update {
            if key != "sessionUpdate" && !value.is_null() {
                first.insert(key, value);
            }
        }
    }
    first
}

fn said<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    let text = value.get(key).and_then(Value::as_str)?.trim();
    Some(text).filter(|text| !text.is_empty())
}

/// The sub-agent a call starts, by the input of the `task` tool OpenCode has
/// (and the agents made from it, or with Claude Code's own tool).
fn launch(call: &Value) -> Option<Launch> {
    let input = call.get("rawInput")?;
    let agent = said(input, "subagent_type")?;
    let task = said(input, "prompt")?;
    let name = said(input, "description").or_else(|| said(call, "title"));
    Some(Launch {
        name: name.unwrap_or(agent).to_string(),
        agent: agent.to_string(),
        task: task.to_string(),
    })
}

/// OpenCode announces the call before its input, under the tool's bare name.
fn waits_for_input(call: &Value) -> bool {
    let input = call.get("rawInput");
    let empty = input.is_none_or(|input| {
        input.is_null() || input.as_object().is_some_and(serde_json::Map::is_empty)
    });
    let over = matches!(call["status"].as_str(), Some("completed" | "failed"));
    empty && !over && said(call, "title") == Some("task")
}

/// The sub-agent's reply in the call's result, without the tags OpenCode
/// puts around it for its model.
fn reply(call: &Value) -> String {
    let lines = call.get("content").map(content_lines).unwrap_or_default();
    let text = match lines.is_empty() {
        false => lines.join("\n"),
        true => {
            let raw = call.get("rawOutput");
            let output = raw.map(|raw| raw.get("output").unwrap_or(raw));
            let output = output.and_then(Value::as_str);
            output.unwrap_or_default().to_string()
        }
    };
    let text = text.trim();
    for tag in ["task_result", "task_error"] {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        if text.starts_with("<task ")
            && let Some((_, rest)) = text.split_once(&open)
            && let Some((inner, _)) = rest.rsplit_once(&close)
        {
            return inner.trim().to_string();
        }
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(launches: &mut Launches, update: Value) -> Read {
        launches.read(update, false, "t1", false)
    }

    fn input() -> Value {
        json!({"description": "List the folder", "prompt": "List every file.", "subagent_type": "explore"})
    }

    fn running(id: &str) -> Value {
        json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": "in_progress",
               "kind": "think", "title": "List the folder", "locations": [], "rawInput": input()})
    }

    fn ended(id: &str, status: &str, text: &str) -> Value {
        json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status,
               "content": [{"type": "content", "content": {"type": "text", "text": text}}]})
    }

    /// What OpenCode 1.19.6 sends for one `task` call.
    #[test]
    fn an_opencode_task_is_a_sub_agent_from_its_start_to_its_reply() {
        let mut launches = Launches::default();
        let first = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "task",
                           "kind": "think", "status": "pending", "locations": [], "rawInput": {}});
        assert_eq!(read(&mut launches, first), Read::Nothing);
        let child = "call:t1:c1";
        assert_eq!(
            read(&mut launches, running("c1")),
            Read::Subagent(vec![
                json!({"sessionUpdate": "subagent_update", "sessionId": child, "title": "List the folder",
                       "description": "explore", "state": {"state": "running"}}),
                json!({"sessionUpdate": "session_message", "messageId": "call:t1:c1:task",
                       "recipientSessionId": child, "content": [{"type": "text", "text": "List every file."}]}),
            ])
        );
        // The same update again starts nothing.
        assert_eq!(read(&mut launches, running("c1")), Read::Subagent(vec![]));
        let result = "<task id=\"ses_1\" state=\"completed\">\n<task_result>\nTwo files.\n</task_result>\n</task>";
        assert_eq!(
            read(&mut launches, ended("c1", "completed", result)),
            Read::Subagent(vec![
                json!({"sessionUpdate": "session_message", "messageId": "call:t1:c1:reply",
                       "senderSessionId": child, "content": [{"type": "text", "text": "Two files."}]}),
                json!({"sessionUpdate": "subagent_update", "sessionId": child,
                       "state": {"state": "idle", "stopReason": "end_turn"}}),
            ])
        );
        // What comes after its end is nobody's.
        assert_eq!(
            read(&mut launches, ended("c1", "completed", result)),
            Read::Nothing
        );
    }

    #[test]
    fn a_failed_call_is_a_failed_sub_agent_and_a_stopped_one_is_stopped() {
        let mut launches = Launches::default();
        let state = |read: Read| match read {
            Read::Subagent(updates) => updates.last().unwrap()["state"].clone(),
            other => panic!("{other:?}"),
        };
        let error = "<task id=\"ses_1\" state=\"error\">\n<task_error>\nNo such model\n</task_error>\n</task>";
        read(&mut launches, running("c1"));
        assert_eq!(
            state(read(&mut launches, ended("c1", "failed", error))),
            json!({"state": "idle", "stopReason": "error", "error": {"message": "No such model"}})
        );
        read(&mut launches, running("c2"));
        let stopped = ended("c2", "failed", "Aborted");
        assert_eq!(
            state(launches.read(stopped, false, "t1", true)),
            json!({"state": "idle", "stopReason": "cancelled"})
        );
        // One the agent says nothing more of ends with the stopped turn only.
        read(&mut launches, running("c3"));
        assert_eq!(launches.end_turn(false), [Value::Null; 0]);
        assert_eq!(
            launches.end_turn(true),
            [
                json!({"sessionUpdate": "subagent_update", "sessionId": "call:t1:c3",
                    "state": {"state": "idle", "stopReason": "cancelled"}})
            ]
        );
        assert_eq!(launches.end_turn(true), [Value::Null; 0]);
    }

    #[test]
    fn any_other_call_goes_on_as_it_is() {
        let mut launches = Launches::default();
        let call = json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Read",
                          "kind": "read", "status": "pending", "rawInput": {}});
        assert_eq!(read(&mut launches, call.clone()), Read::Other(call));
        let text = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hi"}});
        assert_eq!(read(&mut launches, text.clone()), Read::Other(text));
        // A call written before its input told what it is stays that card.
        assert_eq!(
            launches.read(running("c1"), true, "t1", false),
            Read::Other(running("c1"))
        );
        // Something else named `task`: whole at its next update.
        let named = json!({"sessionUpdate": "tool_call", "toolCallId": "c2", "title": "task", "status": "pending"});
        assert_eq!(read(&mut launches, named), Read::Nothing);
        let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c2", "status": "in_progress",
                            "title": null, "rawInput": {"command": "ls"}});
        assert_eq!(
            read(&mut launches, update),
            Read::Other(
                json!({"sessionUpdate": "tool_call", "toolCallId": "c2", "title": "task",
                               "status": "in_progress", "rawInput": {"command": "ls"}})
            )
        );
    }
}
