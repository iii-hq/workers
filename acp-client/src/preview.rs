//! `acp-client::sessions::preview`: the end of a session an agent lists, as
//! the agent replays it on ACP `session/load`, in the shape the ADE's import
//! dialog shows a preview in. Tool inputs and results stay in the worker; the
//! answer is capped so it never weighs on the engine connection.

use std::collections::HashMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::HARNESS_PREFIX;
use crate::history::Loaded;
use crate::manager::Manager;
use crate::runtime::{is_folder, is_session_id};

pub const PREVIEW_MESSAGES: usize = 50;
pub const PREVIEW_CALLS: usize = 50;
pub const PREVIEW_TEXT_CHARS: usize = 16_000;
pub const PREVIEW_FIELD_CHARS: usize = 200;
pub const PREVIEW_BYTES: usize = 1024 * 1024;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PreviewRequest {
    /// `acp-<agent>`, as `<harness>::harness::sessions` is named.
    pub harness: String,
    /// The agent's own id, as its list gave it.
    pub agent_session_id: String,
    /// The folder the session ran in, as its list gave it: the agent starts there.
    pub cwd: String,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PreviewResponse {
    Ok {
        messages: Vec<PreviewMessage>,
        truncated: bool,
    },
    Unsupported {
        message: String,
    },
    /// A chat already continues the session: its messages are there.
    Continued {
        message: String,
    },
    Failed {
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PreviewRole {
    User,
    Assistant,
    FunctionResult,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PreviewMessage {
    pub id: String,
    pub role: PreviewRole,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<PreviewCall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PreviewCall {
    pub id: String,
    pub function_id: String,
    pub arguments: PreviewArguments,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct PreviewArguments {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

impl Manager {
    /// The end of a listed session, as the agent replays it; see the module.
    /// Starts the agent in the session's folder and stops it before it answers.
    pub async fn preview(&self, req: PreviewRequest) -> Result<PreviewResponse, String> {
        let closing = || Err("The acp-client worker is shutting down.".to_string());
        if self.is_closing() {
            return closing();
        }
        let no_agent = || format!("acp-client has no agent {}", req.harness);
        let key = req
            .harness
            .strip_prefix(HARNESS_PREFIX)
            .ok_or_else(no_agent)?;
        let _using = self.installs.using(key).await;
        let entry = self.entry(key).await.ok_or_else(no_agent)?;
        let name = &entry.name;
        let failed = |message: String| Ok(PreviewResponse::Failed { message });
        let (id, cwd) = (&req.agent_session_id, &req.cwd);
        if !is_session_id(id) {
            return failed(format!("{id:?} is not a {name} session id."));
        }
        if !is_folder(cwd) {
            return failed(format!(
                "The folder {cwd} that the {name} session ran in is not there."
            ));
        }
        if self.continued_elsewhere(key, id, None).await? {
            return Ok(PreviewResponse::Continued {
                message: format!(
                    "A chat already continues this {name} session: its messages are in that chat."
                ),
            });
        }
        let one = self.preview_lock(key);
        let Ok(_one) = one.try_lock() else {
            return failed(format!(
                "{name} is replaying another session. Try again in a moment."
            ));
        };
        // The checks above waited on the engine: a shutdown since then must
        // not meet an agent started after it.
        if self.is_closing() {
            return closing();
        }
        Ok(match self.load_history(&entry, id, cwd).await {
            Loaded::CannotLoad => PreviewResponse::Unsupported {
                message: format!("{name} does not replay a session's messages."),
            },
            Loaded::Failed(detail) => {
                tracing::warn!(agent = %key, %detail, "the agent could not replay a session for its preview");
                PreviewResponse::Failed { message: detail }
            }
            Loaded::Replayed(h) => {
                let mut rows = h.before;
                rows.extend(h.rows);
                let (messages, dropped) = preview_messages(&rows);
                PreviewResponse::Ok {
                    messages,
                    truncated: h.cut || dropped,
                }
            }
        })
    }
}

/// The rows `history::from_replay` writes, as preview messages; the bool says
/// something was dropped (a message, a call), not that a string was cut.
pub fn preview_messages(rows: &[Value]) -> (Vec<PreviewMessage>, bool) {
    let mut truncated = false;
    let mut messages = Vec::new();
    let mut ids = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        let message = |role, text: String| PreviewMessage {
            id: format!("h{i}"),
            role,
            text: cut(&text, PREVIEW_TEXT_CHARS),
            calls: Vec::new(),
            call_id: None,
            function_id: None,
            is_error: None,
        };
        match row["role"].as_str() {
            Some("user") => messages.push(message(PreviewRole::User, joined_text(row))),
            Some("assistant") => {
                let mut calls: Vec<PreviewCall> = blocks(row)
                    .filter(|b| b["type"] == "function_call")
                    .map(|b| preview_call(b, short_id(&mut ids, &b["id"])))
                    .collect();
                if calls.len() > PREVIEW_CALLS {
                    calls.truncate(PREVIEW_CALLS);
                    truncated = true;
                }
                let text = joined_text(row);
                if text.is_empty() && calls.is_empty() {
                    continue;
                }
                messages.push(PreviewMessage {
                    calls,
                    ..message(PreviewRole::Assistant, text)
                });
            }
            Some("function_result") => messages.push(PreviewMessage {
                call_id: Some(short_id(&mut ids, &row["function_call_id"])),
                function_id: Some(field(row, "function_id")),
                is_error: Some(row["is_error"].as_bool().unwrap_or(false)),
                ..message(PreviewRole::FunctionResult, String::new())
            }),
            _ => {}
        }
    }
    if messages.len() > PREVIEW_MESSAGES {
        messages.drain(..messages.len() - PREVIEW_MESSAGES);
        truncated = true;
    }
    let mut bytes = serde_json::to_vec(&messages).map_or(0, |v| v.len());
    let mut drop = 0;
    while messages.len() - drop > 1 && bytes > PREVIEW_BYTES {
        // Its own length plus the comma that followed it.
        bytes -= serde_json::to_vec(&messages[drop]).map_or(0, |v| v.len()) + 1;
        drop += 1;
        truncated = true;
    }
    messages.drain(..drop);
    (messages, truncated)
}

fn blocks(row: &Value) -> impl Iterator<Item = &Value> {
    row["content"].as_array().into_iter().flatten()
}

fn joined_text(row: &Value) -> String {
    blocks(row)
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn field(v: &Value, key: &str) -> String {
    cut(v[key].as_str().unwrap_or_default(), PREVIEW_FIELD_CHARS)
}

/// A call's id only joins it to its result, so the preview gives each a short
/// one of its own: two long ids cut at the same place would share an outcome.
fn short_id<'a>(ids: &mut HashMap<&'a str, String>, full: &'a Value) -> String {
    let next = format!("c{}", ids.len());
    ids.entry(full.as_str().unwrap_or_default())
        .or_insert(next)
        .clone()
}

fn preview_call(block: &Value, id: String) -> PreviewCall {
    let args = &block["arguments"];
    let some = |v: &Value| {
        v.as_str()
            .filter(|s| !s.is_empty())
            .map(|s| cut(s, PREVIEW_FIELD_CHARS))
    };
    PreviewCall {
        id,
        function_id: field(block, "function_id"),
        arguments: PreviewArguments {
            title: some(&args["title"]),
            kind: some(&args["kind"]),
            path: args["locations"][0]["path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(cut_start),
            command: some(&args["input"]["command"]),
        },
    }
}

/// The dialog shows a path's file name, so a long path keeps its end.
fn cut_start(s: &str) -> String {
    match s.char_indices().rev().nth(PREVIEW_FIELD_CHARS - 1) {
        Some((at, _)) if at > 0 => format!("…{}", &s[at..]),
        _ => s.to_owned(),
    }
}

fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        None => s.to_owned(),
        Some((at, _)) => format!("{}…", &s[..at]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text(t: &str) -> Value {
        json!({"type": "text", "text": t})
    }

    fn user(blocks: Value) -> Value {
        json!({"role": "user", "content": blocks, "timestamp": 7})
    }

    fn assistant(blocks: Value) -> Value {
        json!({"role": "assistant", "content": blocks, "stop_reason": "end", "agent": "acp-x",
               "provider": "acp-x", "model": "acp-x", "timestamp": 7})
    }

    fn call(id: &str, function_id: &str, arguments: Value) -> Value {
        json!({"type": "function_call", "id": id, "function_id": function_id, "arguments": arguments})
    }

    fn result(call: &str, function_id: &str, is_error: bool) -> Value {
        json!({"role": "function_result", "function_call_id": call, "function_id": function_id,
               "content": [text("out")], "details": null, "is_error": is_error, "timestamp": 7})
    }

    fn wire(rows: &[Value]) -> (Value, bool) {
        let (messages, truncated) = preview_messages(rows);
        (serde_json::to_value(messages).unwrap(), truncated)
    }

    fn ids(messages: &[PreviewMessage]) -> Vec<&str> {
        messages.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn each_row_shape_becomes_a_message() {
        let rows = vec![
            user(json!([text("a"), text("b")])),
            assistant(json!([{"type": "thinking", "text": "hmm"}, text("one"),
                {"type": "image", "mime": "image/png", "data": "AAAA"}, text("two"),
                call("toolu_1", "agent::execute", json!({"title": "Run ls", "kind": "execute",
                    "locations": [{"path": "/work/a.txt"}, {"path": "/work/b.txt"}],
                    "input": {"command": "ls -la", "cwd": "/work"}}))])),
            result("toolu_1", "agent::execute", true),
            assistant(json!([{"type": "thinking", "text": "only a thought"}])),
            assistant(json!([{"type": "image", "mime": "image/png", "data": "AAAA"}])),
        ];
        assert_eq!(
            wire(&rows),
            (
                json!([
                    {"id": "h0", "role": "user", "text": "a\n\nb"},
                    {"id": "h1", "role": "assistant", "text": "one\n\ntwo", "calls": [{"id": "c0", "function_id": "agent::execute",
                        "arguments": {"title": "Run ls", "kind": "execute", "path": "/work/a.txt", "command": "ls -la"}}]},
                    {"id": "h2", "role": "function_result", "text": "", "call_id": "c0", "function_id": "agent::execute", "is_error": true},
                ]),
                false
            )
        );
    }

    #[test]
    fn ids_count_every_row() {
        let rows = vec![
            user(json!([text("a")])),
            assistant(json!([{"type": "thinking", "text": "hmm"}])),
            user(json!([text("b")])),
        ];
        let (messages, _) = preview_messages(&rows);
        assert_eq!(ids(&messages), ["h0", "h2"]);
    }

    #[test]
    fn arguments_keep_only_title_kind_path_and_command() {
        let rows = vec![assistant(json!([
            call(
                "c1",
                "agent::execute",
                json!({"title": "Run", "kind": "execute", "input": {"command": ["ls"]}})
            ),
            call("c2", "harness::ask", json!({"questions": []})),
            call(
                "c3",
                "agent::read",
                json!({"title": "", "kind": "read", "locations": []})
            ),
        ]))];
        let (messages, truncated) = wire(&rows);
        let arguments: Vec<&Value> = messages[0]["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| &c["arguments"])
            .collect();
        assert_eq!(
            arguments,
            [
                &json!({"title": "Run", "kind": "execute"}),
                &json!({}),
                &json!({"kind": "read"})
            ]
        );
        assert!(!truncated);
    }

    #[test]
    fn long_strings_are_cut_by_characters_with_an_ellipsis() {
        let one = |t: &str| {
            let (messages, truncated) = preview_messages(&[user(json!([text(t)]))]);
            assert!(!truncated);
            messages[0].text.clone()
        };
        assert_eq!(one(&"é".repeat(16_001)), "é".repeat(16_000) + "…");
        let emoji = one(&"😀".repeat(16_001));
        assert_eq!(emoji.chars().count(), 16_001);
        assert!(emoji.ends_with("😀…"));
        assert_eq!(one(&"é".repeat(16_000)), "é".repeat(16_000));

        let x = "x".repeat(201);
        let y = "y".repeat(201);
        let path = format!("/{}/notes.txt", "é".repeat(250));
        let rows = vec![
            assistant(json!([call(
                &x,
                &x,
                json!({"title": x, "kind": x,
                "locations": [{"path": path}], "input": {"command": x}})
            )])),
            result(&y, &y, false),
        ];
        let (messages, truncated) = preview_messages(&rows);
        assert!(!truncated);
        let xc = "x".repeat(200) + "…";
        let yc = "y".repeat(200) + "…";
        let c = &messages[0].calls[0];
        assert_eq!(c.id, "c0");
        assert_eq!(c.function_id, xc);
        assert_eq!(
            c.arguments,
            PreviewArguments {
                title: Some(xc.clone()),
                kind: Some(xc.clone()),
                path: Some(format!("…{}/notes.txt", "é".repeat(190))),
                command: Some(xc.clone()),
            }
        );
        assert_eq!(messages[1].call_id.as_deref(), Some("c1"));
        assert_eq!(messages[1].function_id.as_deref(), Some(yc.as_str()));
    }

    #[test]
    fn long_ids_with_the_same_start_keep_their_own_results() {
        let (a, b) = ("x".repeat(200) + "A", "x".repeat(200) + "B");
        let rows = vec![
            assistant(json!([
                call(&a, "agent::read", json!({})),
                call(&b, "agent::read", json!({}))
            ])),
            result(&a, "agent::read", true),
            result(&b, "agent::read", false),
        ];
        let (messages, _) = preview_messages(&rows);
        let outcome = |call: &PreviewCall| {
            let of: Vec<_> = messages
                .iter()
                .filter(|m| m.call_id.as_deref() == Some(call.id.as_str()))
                .map(|m| m.is_error)
                .collect();
            assert_eq!(of.len(), 1);
            of[0]
        };
        let calls = &messages[0].calls;
        assert_eq!(outcome(&calls[0]), Some(true));
        assert_eq!(outcome(&calls[1]), Some(false));
    }

    #[test]
    fn the_last_50_messages_are_kept_and_results_count() {
        let users = |n: usize| -> Vec<Value> { (0..n).map(|_| user(json!([text("a")]))).collect() };
        let (messages, truncated) = preview_messages(&users(60));
        assert_eq!(messages.len(), 50);
        assert_eq!(messages[0].id, "h10");
        assert_eq!(messages[49].id, "h59");
        assert!(truncated);

        let (messages, truncated) = preview_messages(&users(50));
        assert_eq!(messages.len(), 50);
        assert!(!truncated);

        let rows: Vec<Value> = (0..30)
            .flat_map(|i| {
                let c = format!("c{i}");
                [
                    assistant(json!([call(&c, "agent::read", json!({}))])),
                    result(&c, "agent::read", false),
                ]
            })
            .collect();
        let (messages, truncated) = preview_messages(&rows);
        assert_eq!(messages.len(), 50);
        assert_eq!(messages[0].id, "h10");
        assert_eq!(messages[0].role, PreviewRole::Assistant);
        assert_eq!(messages[49].id, "h59");
        assert_eq!(messages[49].role, PreviewRole::FunctionResult);
        assert!(truncated);
    }

    #[test]
    fn an_assistant_row_keeps_50_calls() {
        let calls: Vec<Value> = (0..60)
            .map(|i| call(&format!("c{i}"), "agent::read", json!({})))
            .collect();
        let (messages, truncated) = preview_messages(&[assistant(Value::Array(calls))]);
        let got: Vec<&str> = messages[0].calls.iter().map(|c| c.id.as_str()).collect();
        let want: Vec<String> = (0..50).map(|i| format!("c{i}")).collect();
        assert_eq!(got, want);
        assert!(truncated);
    }

    #[test]
    fn the_byte_cap_drops_the_oldest_and_never_empties_the_answer() {
        let s = "\u{1}".repeat(300);
        let heavy = || {
            let mut blocks = vec![text(&"\u{1}".repeat(20_000))];
            blocks.extend((0..50).map(|_| {
                call(&s, &s, json!({"title": s, "kind": s, "locations": [{"path": s}], "input": {"command": s}}))
            }));
            assistant(Value::Array(blocks))
        };
        let (messages, truncated) = preview_messages(&[heavy(), heavy(), heavy()]);
        assert!(truncated);
        assert!(serde_json::to_vec(&messages).unwrap().len() <= PREVIEW_BYTES);
        assert_eq!(ids(&messages), ["h1", "h2"]);
        for m in &messages {
            assert!(serde_json::to_vec(m).unwrap().len() < 512 * 1024);
        }
    }

    #[test]
    fn the_request_tolerates_the_callers_key_and_the_answer_is_tagged() {
        assert!(
            serde_json::from_value::<PreviewRequest>(
                json!({"harness": "acp-x", "agent_session_id": "s", "cwd": "/w", "_caller_worker_id": "w"})
            )
            .is_ok()
        );
        assert_eq!(
            serde_json::to_value(PreviewResponse::Unsupported {
                message: "m".into()
            })
            .unwrap(),
            json!({"status": "unsupported", "message": "m"})
        );
        assert_eq!(
            serde_json::to_value(PreviewResponse::Continued {
                message: "m".into()
            })
            .unwrap(),
            json!({"status": "continued", "message": "m"})
        );
        assert_eq!(
            serde_json::to_value(PreviewResponse::Ok {
                messages: vec![],
                truncated: false
            })
            .unwrap(),
            json!({"status": "ok", "messages": [], "truncated": false})
        );
    }
}
