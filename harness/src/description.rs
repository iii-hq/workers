//! `harness::set-description` (chat-projects D1, D13): the agent keeps its
//! conversation's one-line description, and names a new conversation once,
//! inside the turn it is already running.
//!
//! The model sees it as a tool in the cached tools block (in every exposure
//! mode); the turn loop answers the call with the turn's own session id, next
//! to `harness::ask`, so the model cannot write another session. The
//! registered handler only answers direct calls, always with an error. Every
//! write is one `session::patch-meta` (D9). This module holds the request and
//! response shapes and the pure decision; the turn loop does the I/O.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::call::ResultData;
use crate::clients::session::{MetaPatch, SessionSummary};
use crate::error::HarnessError;
use crate::types::content::ContentBlock;
use crate::types::model::AgentFunction;

pub const SET_DESCRIPTION_ID: &str = "harness::set-description";

/// The tool description (chat-projects §1.2.3), without the spec's "when you
/// finish" cue, which read as a signal to stop.
pub const TOOL_DESC: &str = "Set this conversation's one-line description, shown under its name in every client. Call it when the goal or the state of the work changes in a way the user would want to see at a glance: once you understand the task, when you open a pull request, when you get blocked. Under 100 characters, plain text, no trailing period. Call it together with your other tool calls or beside your reply text, and never mention it. Set `work_remains` to false only when this message's text is your complete final reply and you will make no more calls; otherwise true. Pass `title` only for a new conversation, as a short name of 2 to 6 words.";

pub const MAX_DESCRIPTION_CHARS: usize = 140;
pub const MAX_TITLE_CHARS: usize = 60;
/// Descriptions kept in `description_history`, newest first.
pub const HISTORY_KEPT: usize = 5;
/// The refusal when the user wrote the description (`description_manual`).
pub const USER_WROTE_IT: &str = "The user wrote this description; leave it.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SetDescriptionRequest {
    /// 1-140 characters, one line.
    #[schemars(length(min = 1, max = 140))]
    pub description: String,
    /// 1-60 characters; honoured once, for a conversation nobody named yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 60))]
    pub title: Option<String>,
    /// false when the text beside this call is the final reply and no calls
    /// follow: the turn ends on that text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_remains: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SetDescriptionResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Set when a `title` was passed and not written: the user named the
    /// conversation, or the agent already did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_ignored: Option<bool>,
}

/// Why a direct call fails: only the turn loop knows whose conversation it is.
pub const DIRECT_CALL_MESSAGE: &str = "harness::set-description only works inside an agent turn, for \
     the conversation the turn runs in: call it from a model turn, not directly";

/// The registered handler, reached only by a direct call.
pub async fn direct_handle(
    _req: SetDescriptionRequest,
) -> Result<SetDescriptionResponse, HarnessError> {
    Err(HarnessError::InvalidRequest(DIRECT_CALL_MESSAGE.into()))
}

/// The tool the model is offered, when the dispatch policy allows it and
/// `descriptions.agent_writes` is on.
pub fn tool() -> AgentFunction {
    AgentFunction {
        name: SET_DESCRIPTION_ID.to_string(),
        description: TOOL_DESC.to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "description": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": MAX_DESCRIPTION_CHARS,
                    "description": "The one-line description: under 100 characters, plain text, no trailing period."
                },
                "title": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": MAX_TITLE_CHARS,
                    "description": "Only for a new conversation: a short name of 2 to 6 words."
                },
                "work_remains": {
                    "type": "boolean",
                    "description": "false only when the text in this same message is your complete final reply and you will make no more calls this turn; true when work remains."
                }
            },
            "required": ["description", "work_remains"]
        }),
        label: None,
        execution_mode: Some("sequential".to_string()),
    }
}

/// Trim, collapse every run of whitespace (line breaks included) to one
/// space, and cut at `max` characters.
pub fn one_line(raw: &str, max: usize) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// What the turn loop does with one call.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    /// Answer without writing.
    Answer(SetDescriptionResponse),
    /// Write `patch` with one `session::patch-meta`, then answer.
    Write {
        patch: MetaPatch,
        response: SetDescriptionResponse,
    },
}

fn refused(reason: &str) -> Decision {
    Decision::Answer(SetDescriptionResponse {
        ok: false,
        reason: Some(reason.to_string()),
        title_ignored: None,
    })
}

fn flag(metadata: &Map<String, Value>, key: &str) -> bool {
    metadata.get(key).and_then(Value::as_bool) == Some(true)
}

/// Decide one call against the conversation as stored. `now_ms` stamps
/// `description_at_ms`.
pub fn decide(args: &Value, current: &SessionSummary, now_ms: i64) -> Decision {
    let request: SetDescriptionRequest = match serde_json::from_value(args.clone()) {
        Ok(request) => request,
        Err(error) => return refused(&format!("invalid arguments: {error}")),
    };
    let description = one_line(&request.description, MAX_DESCRIPTION_CHARS);
    if description.is_empty() {
        return refused("empty");
    }
    let empty = Map::new();
    let metadata = current.metadata.as_ref().unwrap_or(&empty);
    if flag(metadata, "description_manual") {
        return refused(USER_WROTE_IT);
    }

    let title = request
        .title
        .as_deref()
        .map(|title| one_line(title, MAX_TITLE_CHARS))
        .filter(|title| !title.is_empty());
    // A client's provisional title (chat-ux W3.3) is no name yet.
    let title_allowed = !flag(metadata, "title_manual")
        && metadata
            .get("title_by")
            .is_none_or(|by| by.as_str() == Some(crate::titles::CLIENT));
    let title_ignored = request.title.is_some() && (!title_allowed || title.is_none());
    let write_title = title.filter(|_| title_allowed);

    let response = SetDescriptionResponse {
        ok: true,
        reason: None,
        title_ignored: title_ignored.then_some(true),
    };
    let same_description = description == current.description;
    if same_description && write_title.is_none() {
        return Decision::Answer(response);
    }

    let mut patch = MetaPatch::default();
    if !same_description {
        let mut history: Vec<Value> = Vec::new();
        if !current.description.trim().is_empty() {
            history.push(json!({
                "text": current.description,
                "by": metadata
                    .get("description_by")
                    .and_then(Value::as_str)
                    .unwrap_or("user"),
                "at_ms": metadata
                    .get("description_at_ms")
                    .and_then(Value::as_i64)
                    .unwrap_or(current.updated_at),
            }));
        }
        if let Some(older) = metadata
            .get("description_history")
            .and_then(Value::as_array)
        {
            history.extend(older.iter().cloned());
        }
        history.truncate(HISTORY_KEPT);
        patch.description = Some(description);
        patch.set.insert("description_by".into(), json!("agent"));
        patch.set.insert("description_at_ms".into(), json!(now_ms));
        patch
            .set
            .insert("description_history".into(), Value::Array(history));
    }
    if let Some(title) = write_title {
        // Clients name a sub-agent by its display name before its title.
        if let Some(display) = metadata.get("subagent_display").and_then(Value::as_object) {
            let mut display = display.clone();
            let name = one_line(&title, crate::subagent::DISPLAY_NAME_CHARS);
            display.insert("name".into(), json!(name));
            patch
                .set
                .insert("subagent_display".into(), Value::Object(display));
        }
        patch.title = Some(title);
        patch.set.insert("title_by".into(), json!("agent"));
    }
    Decision::Write { patch, response }
}

/// The function result the model reads.
pub fn result(response: &SetDescriptionResponse) -> ResultData {
    let details = serde_json::to_value(response).unwrap_or(Value::Null);
    ResultData {
        content: vec![ContentBlock::text(details.to_string())],
        is_error: false,
        details,
    }
}

/// The result when the session-manager write failed.
pub fn write_failed(error: &HarnessError) -> ResultData {
    ResultData {
        content: vec![ContentBlock::text(format!(
            "The description could not be saved: {error}"
        ))],
        is_error: true,
        details: json!({ "ok": false, "reason": "write_failed" }),
    }
}

/// Whether a step ends on its reply text: it has reply text and no
/// submit_result, and its only calls are descriptions that all say
/// `work_remains: false` and `harness::todo` lists with no open item.
/// Degraded arguments never count: the flag in them cannot be trusted.
/// Anything else goes on like an ordinary call step, so an announcement
/// beside a description or an open list never ends the turn early.
pub fn ends_on_reply<'a>(
    mut calls: impl Iterator<Item = (&'a str, &'a Value)>,
    has_reply_text: bool,
    has_submit: bool,
) -> bool {
    let mut any = false;
    let all = calls.all(|(id, args)| {
        any = true;
        (id == crate::todo::TODO_ID && crate::todo::closes(args))
            || (id == SET_DESCRIPTION_ID
                && !crate::call::arguments_degraded(args)
                && args.get("work_remains").and_then(Value::as_bool) == Some(false))
    });
    any && all && has_reply_text && !has_submit
}

/// Whether a call only keeps the turn's own bookkeeping (its description or
/// its execution list), so it never needs the model to read its result.
pub fn is_bookkeeping(function_id: &str) -> bool {
    function_id == SET_DESCRIPTION_ID || function_id == crate::todo::TODO_ID
}

/// Whether an assistant message carries reply text (not only thinking or calls).
pub fn has_reply_text(content: &[ContentBlock]) -> bool {
    content.iter().any(|block| match block {
        ContentBlock::Text { text, .. } => !text.trim().is_empty(),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(description: &str, metadata: Value) -> SessionSummary {
        SessionSummary {
            session_id: "s_1".into(),
            title: "New conversation".into(),
            description: description.into(),
            metadata: metadata.as_object().cloned(),
            updated_at: 50,
            ..SessionSummary::default()
        }
    }

    fn write(decision: Decision) -> (MetaPatch, SetDescriptionResponse) {
        match decision {
            Decision::Write { patch, response } => (patch, response),
            other => panic!("expected a write, got {other:?}"),
        }
    }

    fn answer(decision: Decision) -> SetDescriptionResponse {
        match decision {
            Decision::Answer(response) => response,
            other => panic!("expected an answer, got {other:?}"),
        }
    }

    #[test]
    fn the_tool_carries_the_exact_description() {
        let tool = tool();
        assert_eq!(tool.name, "harness::set-description");
        assert!(
            tool.description
                .starts_with("Set this conversation's one-line description")
        );
        assert!(
            tool.description
                .ends_with("as a short name of 2 to 6 words.")
        );
        // Nothing in it may read as a cue to stop working.
        for cue in ["when you finish", "at the end of your reply"] {
            assert!(!tool.description.contains(cue), "{cue}");
        }
        assert_eq!(
            tool.parameters["required"],
            json!(["description", "work_remains"])
        );
    }

    #[test]
    fn text_is_trimmed_collapsed_and_cut() {
        assert_eq!(
            one_line("  Fixing   the\nlogin\t form  ", 140),
            "Fixing the login form"
        );
        let long = "é".repeat(200);
        assert_eq!(one_line(&long, 140).chars().count(), 140);
        assert_eq!(
            answer(decide(
                &json!({ "description": " \n " }),
                &session("", json!({})),
                1
            ))
            .reason
            .as_deref(),
            Some("empty")
        );
    }

    /// The lock: a description the user wrote is never overwritten.
    #[test]
    fn a_user_description_is_locked() {
        let current = session(
            "Mine",
            json!({ "description_manual": true, "description_by": "user" }),
        );
        let response = answer(decide(&json!({ "description": "Theirs" }), &current, 1));
        assert!(!response.ok);
        assert_eq!(response.reason.as_deref(), Some(USER_WROTE_IT));
    }

    #[test]
    fn the_same_text_is_a_no_op() {
        let current = session(
            "Fixing the login form",
            json!({ "description_by": "agent" }),
        );
        let response = answer(decide(
            &json!({ "description": "  Fixing  the login form " }),
            &current,
            9,
        ));
        assert_eq!(
            response,
            SetDescriptionResponse {
                ok: true,
                reason: None,
                title_ignored: None
            }
        );
    }

    /// The old description is pushed into the history, newest first, five kept.
    #[test]
    fn the_history_keeps_the_last_five_newest_first() {
        let older: Vec<Value> = (0..5)
            .map(|i| json!({ "text": format!("d{i}"), "by": "agent", "at_ms": 10 - i }))
            .collect();
        let current = session(
            "Current",
            json!({ "description_by": "user", "description_at_ms": 40, "description_history": older }),
        );
        let (patch, response) = write(decide(&json!({ "description": "Next" }), &current, 99));
        assert!(response.ok);
        assert_eq!(patch.description.as_deref(), Some("Next"));
        assert_eq!(patch.set["description_by"], "agent");
        assert_eq!(patch.set["description_at_ms"], 99);
        let history = patch.set["description_history"].as_array().unwrap();
        assert_eq!(history.len(), 5);
        assert_eq!(
            history[0],
            json!({ "text": "Current", "by": "user", "at_ms": 40 })
        );
        assert_eq!(history[4]["text"], "d3");
        assert!(patch.title.is_none());
        assert!(patch.unset.is_empty());

        // A first description has an empty history.
        let (patch, _) = write(decide(
            &json!({ "description": "First" }),
            &session("", json!({})),
            1,
        ));
        assert_eq!(patch.set["description_history"], json!([]));
    }

    /// D13: the title is written once, only while nobody named the conversation.
    #[test]
    fn the_title_is_honoured_once() {
        let (patch, response) = write(decide(
            &json!({ "description": "Fixing login", "title": " Login   form fix " }),
            &session("", json!({})),
            1,
        ));
        assert_eq!(patch.title.as_deref(), Some("Login form fix"));
        assert_eq!(patch.set["title_by"], "agent");
        assert!(!patch.set.contains_key("subagent_display"));
        assert_eq!(response.title_ignored, None);

        // A sub-agent, named by its caller, keeps its icon and color.
        let display = json!({ "name": "Explore", "icon": "search", "color": "blue" });
        let (patch, response) = write(decide(
            &json!({ "description": "Fixing login", "title": "Login form fix" }),
            &session("", json!({ "subagent_display": display })),
            1,
        ));
        assert_eq!(patch.title.as_deref(), Some("Login form fix"));
        assert_eq!(
            patch.set["subagent_display"],
            json!({ "name": "Login form fix", "icon": "search", "color": "blue" })
        );
        assert_eq!(response.title_ignored, None);

        // Named by the agent before.
        let (patch, response) = write(decide(
            &json!({ "description": "Next step", "title": "Other" }),
            &session("Fixing login", json!({ "title_by": "agent" })),
            2,
        ));
        assert!(patch.title.is_none());
        assert!(!patch.set.contains_key("title_by"));
        assert_eq!(response.title_ignored, Some(true));

        // Named by the user.
        let response = answer(decide(
            &json!({ "description": "Fixing login", "title": "Other" }),
            &session("Fixing login", json!({ "title_manual": true })),
            3,
        ));
        assert_eq!(response.title_ignored, Some(true));

        // Named by the harness after the first turn.
        let response = answer(decide(
            &json!({ "description": "Fixing login", "title": "Other" }),
            &session("Fixing login", json!({ "title_by": "harness" })),
            3,
        ));
        assert_eq!(response.title_ignored, Some(true));

        // A client's provisional title is no name yet (chat-ux W3.3).
        let (patch, response) = write(decide(
            &json!({ "description": "Fixing login", "title": "Login form fix" }),
            &session("Fixing login", json!({ "title_by": "client" })),
            3,
        ));
        assert_eq!(patch.title.as_deref(), Some("Login form fix"));
        assert_eq!(patch.set["title_by"], "agent");
        assert_eq!(response.title_ignored, None);

        // The same description with a title still allowed writes the title only.
        let (patch, _) = write(decide(
            &json!({ "description": "Fixing login", "title": "Login fix" }),
            &session("Fixing login", json!({})),
            4,
        ));
        assert!(patch.description.is_none());
        assert_eq!(patch.title.as_deref(), Some("Login fix"));
    }

    #[test]
    fn a_step_ends_on_its_reply_only_when_every_description_says_done() {
        let done = json!({ "description": "d", "work_remains": false });
        let more = json!({ "description": "d", "work_remains": true });
        let missing = json!({ "description": "d" });
        let string = json!({ "description": "d", "work_remains": "false" });
        let degraded = json!({ "description": "d", "work_remains": false, "_partial": true });
        let d = SET_DESCRIPTION_ID;
        let ends = |calls: &[(&str, &Value)], text: bool, submit: bool| {
            ends_on_reply(calls.iter().copied(), text, submit)
        };
        assert!(ends(&[(d, &done)], true, false));
        assert!(ends(&[(d, &done), (d, &done)], true, false));
        assert!(!ends(&[(d, &done)], false, false), "no reply text");
        assert!(
            !ends(&[(d, &done), ("shell::exec", &json!({}))], true, false),
            "mixed"
        );
        assert!(!ends(&[(d, &done)], true, true), "submit_result");
        assert!(!ends(&[(d, &more)], true, false), "true");
        assert!(!ends(&[(d, &missing)], true, false), "missing");
        assert!(!ends(&[(d, &string)], true, false), "wrong type");
        assert!(
            !ends(&[(d, &done), (d, &more)], true, false),
            "one says more"
        );
        assert!(!ends(&[(d, &degraded)], true, false), "degraded");
        assert!(!ends(&[], true, false), "no calls");
        assert!(has_reply_text(&[ContentBlock::text("Done.")]));
        assert!(!has_reply_text(&[ContentBlock::text("  ")]));
    }

    #[test]
    fn a_closing_todo_is_bookkeeping_for_the_turn_end() {
        let t = crate::todo::TODO_ID;
        let closed = json!({ "items": [{ "label": "a", "status": "completed" }] });
        let open = json!({ "items": [{ "label": "a", "status": "in_progress" }] });
        let d = SET_DESCRIPTION_ID;
        let done = json!({ "description": "x", "work_remains": false });
        let more = json!({ "description": "x", "work_remains": true });
        let ends = |calls: &[(&str, &Value)], text: bool, submit: bool| {
            ends_on_reply(calls.iter().copied(), text, submit)
        };
        assert!(ends(&[(t, &closed)], true, false));
        assert!(ends(&[(t, &closed), (d, &done)], true, false));
        assert!(!ends(&[(t, &closed), (d, &more)], true, false));
        assert!(!ends(&[(t, &open)], true, false));
        assert!(!ends(&[(t, &open), (d, &done)], true, false));
        assert!(!ends(&[(t, &closed)], false, false), "no reply text");
        assert!(!ends(&[(t, &closed)], true, true), "submit_result");
        assert!(
            !ends(&[(t, &closed), ("shell::exec", &json!({}))], true, false),
            "mixed"
        );
        assert!(is_bookkeeping(t) && is_bookkeeping(d) && !is_bookkeeping("shell::exec"));
    }

    #[test]
    fn work_remains_does_not_change_the_decision() {
        let current = session("Old", json!({}));
        for flag in [json!(true), json!(false)] {
            assert_eq!(
                decide(
                    &json!({ "description": "New", "work_remains": flag }),
                    &current,
                    5
                ),
                decide(&json!({ "description": "New" }), &current, 5)
            );
        }
    }
}
