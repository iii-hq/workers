//! Sub-agents an agent shows only as a tool call. ACP's sub-agents
//! capability is young: OpenCode, say, runs a sub-agent in its `task` tool
//! and reports nothing but that call. Its input names the sub-agent and
//! gives its task, and its result is the reply, which is what a card and a
//! session of its own need: the call is read here as the updates an agent
//! with the capability sends, and [`crate::subagents`] does the rest. What
//! the sub-agent does meanwhile is not told, so its transcript holds its
//! task and its reply.
//!
//! Antigravity's `invoke_subagent` ends as soon as the sub-agent started,
//! with no result, and the turn ends after every sub-agent did: its
//! sub-agents end with the turn, and their replies are not told. Some of
//! their own calls are, on the conversation's session, with the id of the
//! sub-agent's conversation before the call's. Nothing says which launch that
//! conversation came from, and the order they come in does not either, so a
//! call goes to a sub-agent only when it can be no other's.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::transcript::content_lines;

/// How the turn that launched them ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TurnEnd {
    Finished,
    Stopped,
    Failed,
}

/// How an update of the conversation's own session goes on.
#[derive(Debug, PartialEq)]
pub enum Read {
    /// No sub-agent's: to be written as any other, as it is here.
    Other(Value),
    /// Nothing to show for it.
    Nothing,
    /// A sub-agent's: what `Subagents::conversation` takes instead of it.
    Subagent(Vec<Value>),
    /// The sub-agent `child`'s own call, for its transcript, once
    /// `Subagents::conversation` took `first`.
    Step {
        child: String,
        first: Option<Value>,
        update: Value,
    },
}

enum Call {
    /// Its input has not come, so what it is for is not known yet.
    Held(Value),
    /// The sub-agent it runs, the output its updates gave so far, and
    /// whether it ended.
    Subagent {
        child: String,
        output: Value,
        done: bool,
    },
}

/// The tool calls that run a sub-agent, by their id.
#[derive(Default)]
pub struct Launches {
    calls: HashMap<String, Call>,
    /// The sub-agents that work on after their call ended.
    background: Vec<String>,
    /// The sub-agents' conversations by id, and whose each is: `None` when
    /// it could be more than one's. Settled at its first call, for good.
    conversations: HashMap<String, Option<String>>,
}

struct Launch {
    name: String,
    agent: Option<String>,
    task: String,
    /// The call ends when the sub-agent starts.
    background: bool,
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
        if let Some(child) = self.runs(&id) {
            // One that had ended works again.
            let first = (!self.background.contains(&child)).then(|| {
                self.background.push(child.clone());
                running(&child)
            });
            return Read::Step {
                child,
                first,
                update,
            };
        }
        let mut out = Vec::new();
        let (child, whole) = match self.calls.remove(&id) {
            Some(ended @ Call::Subagent { done: true, .. }) => {
                self.calls.insert(id, ended);
                return Read::Nothing;
            }
            // The last update may carry only its status.
            Some(Call::Subagent { child, output, .. }) => (child, merged(output, update)),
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
                let mut start = running(&child);
                start["title"] = json!(launch.name);
                if let Some(agent) = launch.agent {
                    start["description"] = json!(agent);
                }
                out.push(start);
                if launch.background {
                    self.background.push(child.clone());
                }
                out.push(json!({
                    "sessionUpdate": "session_message", "messageId": format!("{child}:task"),
                    "recipientSessionId": child, "content": [{"type": "text", "text": launch.task}],
                }));
                (child, whole)
            }
        };
        let status = whole.get("status").and_then(Value::as_str);
        let done = matches!(status, Some("completed" | "failed"));
        let output = match done {
            true => Value::Null,
            false => json!({"content": whole["content"], "rawOutput": whole["rawOutput"]}),
        };
        let call = Call::Subagent {
            child: child.clone(),
            output,
            done,
        };
        self.calls.insert(id, call);
        if done {
            let text = reply(&whole);
            let failed = status == Some("failed");
            if !failed && text.is_empty() && self.background.contains(&child) {
                return Read::Subagent(out);
            }
            self.background.retain(|c| *c != child);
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
        Read::Subagent(out)
    }

    /// The turn is over: the updates that say so of the sub-agents that end
    /// with it. Those are the ones in the background, and all of them when
    /// the turn was stopped. A call whose input never came shows nothing.
    /// The next turn may use the ids of ended calls again.
    pub fn end_turn(&mut self, end: TurnEnd) -> Vec<Value> {
        let background = std::mem::take(&mut self.background);
        let mut out: Vec<Value> = background
            .iter()
            .map(|child| match end {
                TurnEnd::Finished => idle(child, json!({"stopReason": "end_turn"})),
                TurnEnd::Stopped => idle(child, json!({"stopReason": "cancelled"})),
                TurnEnd::Failed => update(child, json!({"state": "unknown"})),
            })
            .collect();
        self.calls.retain(|_, call| match call {
            Call::Subagent {
                child, done: false, ..
            } if !background.contains(child) => {
                if end == TurnEnd::Stopped {
                    out.push(idle(child, json!({"stopReason": "cancelled"})));
                }
                end != TurnEnd::Stopped
            }
            Call::Subagent { .. } | Call::Held(_) => false,
        });
        out
    }

    /// The sub-agent whose own call `id` is, when that is certain.
    fn runs(&mut self, id: &str) -> Option<String> {
        let (conversation, _) = id.split_once(':').filter(|(c, _)| is_uuid(c))?;
        if let Some(whose) = self.conversations.get(conversation) {
            return whose.clone();
        }
        let taken = |child: &String| {
            let mut whose = self.conversations.values();
            whose.any(|w| w.as_ref() == Some(child))
        };
        let mut free = self.background.iter().filter(|child| !taken(child));
        let whose = match (free.next(), free.next()) {
            (Some(only), None) => Some(only.clone()),
            _ => None,
        };
        self.conversations
            .insert(conversation.to_string(), whose.clone());
        whose
    }
}

pub(crate) fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

fn update(child: &str, state: Value) -> Value {
    json!({"sessionUpdate": "subagent_update", "sessionId": child, "state": state})
}

fn running(child: &str) -> Value {
    update(child, json!({"state": "running"}))
}

fn idle(child: &str, mut state: Value) -> Value {
    state["state"] = json!("idle");
    update(child, state)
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
/// (and the agents made from it, or with Claude Code's own tool) or of
/// Antigravity's `invoke_subagent`.
fn launch(call: &Value) -> Option<Launch> {
    let input = call.get("rawInput")?;
    if let (Some(agent), Some(task)) = (said(input, "TypeName"), said(input, "Prompt")) {
        return Some(Launch {
            name: said(input, "Role").unwrap_or(task).to_string(),
            // `self`: another of the agent itself.
            agent: Some(agent.to_string()).filter(|agent| agent != "self"),
            task: task.to_string(),
            background: true,
        });
    }
    let agent = said(input, "subagent_type")?;
    let task = said(input, "prompt")?;
    let name = said(input, "description").or_else(|| said(call, "title"));
    Some(Launch {
        name: name.unwrap_or(agent).to_string(),
        agent: Some(agent.to_string()),
        task: task.to_string(),
        background: false,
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
    fn output_that_came_before_the_end_is_the_reply() {
        let said = |launches: &mut Launches, id: &str, end: Value| {
            let Read::Subagent(updates) = read(launches, end) else {
                panic!("{id}")
            };
            updates
        };
        let only_status = |id: &str, status: &str| json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status});
        let mut launches = Launches::default();
        read(&mut launches, running("c1"));
        read(&mut launches, ended("c1", "in_progress", "One file."));
        read(&mut launches, ended("c1", "in_progress", "Two files."));
        read(&mut launches, running("c1"));
        let updates = said(&mut launches, "c1", only_status("c1", "completed"));
        assert_eq!(updates[0]["content"][0]["text"], "Two files.");

        // What the last update says replaces it.
        read(&mut launches, running("c2"));
        read(&mut launches, ended("c2", "in_progress", "One file."));
        let updates = said(&mut launches, "c2", ended("c2", "completed", "Three."));
        assert_eq!(updates[0]["content"][0]["text"], "Three.");

        read(&mut launches, running("c3"));
        read(
            &mut launches,
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "c3",
                   "status": "in_progress", "rawOutput": {"output": "No such model"}}),
        );
        let updates = said(&mut launches, "c3", only_status("c3", "failed"));
        assert_eq!(updates[0]["state"]["error"]["message"], "No such model");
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
        assert_eq!(launches.end_turn(TurnEnd::Finished), [Value::Null; 0]);
        assert_eq!(
            launches.end_turn(TurnEnd::Stopped),
            [
                json!({"sessionUpdate": "subagent_update", "sessionId": "call:t1:c3",
                    "state": {"state": "idle", "stopReason": "cancelled"}})
            ]
        );
        assert_eq!(launches.end_turn(TurnEnd::Stopped), [Value::Null; 0]);
    }

    /// What Antigravity 1.6.1 sends for one `invoke_subagent` call.
    fn invoked(launches: &mut Launches, id: &str, role: &str) -> String {
        let call = |kind: &str, status: &str| {
            json!({"sessionUpdate": kind, "toolCallId": id, "name": "invoke_subagent", "status": status,
                   "kind": "other", "title": "Run invoke_subagent",
                   "rawInput": {"Prompt": "Count the files.", "Role": role, "TypeName": "self"}})
        };
        let child = format!("call:t1:{id}");
        assert_eq!(
            read(launches, call("tool_call", "in_progress")),
            Read::Subagent(vec![
                json!({"sessionUpdate": "subagent_update", "sessionId": child, "title": role,
                       "state": {"state": "running"}}),
                json!({"sessionUpdate": "session_message", "messageId": format!("{child}:task"),
                       "recipientSessionId": child,
                       "content": [{"type": "text", "text": "Count the files."}]}),
            ])
        );
        // It only started.
        let started = read(launches, call("tool_call_update", "completed"));
        assert_eq!(started, Read::Subagent(vec![]));
        child
    }

    const ONE: &str = "2218a73e-49e5-47b4-9d92-fe08d64959f0";
    const TWO: &str = "037c88c5-0b82-40cc-8ad6-4576aa636d5b";

    fn step(conversation: &str) -> Value {
        json!({"sessionUpdate": "tool_call", "toolCallId": format!("{conversation}:call_1"),
               "kind": "execute", "status": "pending", "title": "ls", "rawInput": {"CommandLine": "ls"}})
    }

    #[test]
    fn an_antigravity_sub_agent_works_until_the_turn_ends() {
        let ends = [
            (
                TurnEnd::Finished,
                json!({"state": "idle", "stopReason": "end_turn"}),
            ),
            (
                TurnEnd::Stopped,
                json!({"state": "idle", "stopReason": "cancelled"}),
            ),
            (TurnEnd::Failed, json!({"state": "unknown"})),
        ];
        for (end, state) in ends {
            let mut launches = Launches::default();
            let child = invoked(&mut launches, "c1", "Count files");
            assert_eq!(
                launches.end_turn(end),
                [json!({"sessionUpdate": "subagent_update", "sessionId": child, "state": state})]
            );
            assert_eq!(launches.end_turn(end), [Value::Null; 0]);
        }
    }

    #[test]
    fn a_background_sub_agents_calls_are_its_own_when_they_can_be_no_others() {
        let mut launches = Launches::default();
        let own = |child: &str, first: Option<Value>, conversation: &str| Read::Step {
            child: child.into(),
            first,
            update: step(conversation),
        };
        // Nothing was launched, and it stays the conversation's.
        let early = "11111111-0b82-40cc-8ad6-4576aa636d5b";
        assert_eq!(read(&mut launches, step(early)), Read::Other(step(early)));
        let one = invoked(&mut launches, "c1", "One");
        assert_eq!(read(&mut launches, step(early)), Read::Other(step(early)));
        assert_eq!(read(&mut launches, step(ONE)), own(&one, None, ONE));
        // The other conversation is the only other sub-agent's.
        let two = invoked(&mut launches, "c2", "Two");
        assert_eq!(read(&mut launches, step(TWO)), own(&two, None, TWO));
        assert_eq!(read(&mut launches, step(ONE)), own(&one, None, ONE));
        // Given more work in a later turn, it works again until that one ends.
        launches.end_turn(TurnEnd::Finished);
        let again = json!({"sessionUpdate": "subagent_update", "sessionId": one, "state": {"state": "running"}});
        assert_eq!(read(&mut launches, step(ONE)), own(&one, Some(again), ONE));
        assert_eq!(read(&mut launches, step(ONE)), own(&one, None, ONE));
        assert_eq!(launches.end_turn(TurnEnd::Finished).len(), 1);

        // Two at once: whose it is cannot be told, now or later.
        let mut launches = Launches::default();
        invoked(&mut launches, "c1", "One");
        invoked(&mut launches, "c2", "Two");
        assert_eq!(read(&mut launches, step(ONE)), Read::Other(step(ONE)));
        launches.end_turn(TurnEnd::Finished);
        invoked(&mut launches, "c3", "Three");
        assert_eq!(read(&mut launches, step(ONE)), Read::Other(step(ONE)));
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
