//! `iii_chat_read`.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::chat::Records;
use super::{Access, Env, May, ask, short, within};
use crate::bus::Bus;

const TAIL_FN: &str = "session::messages-tail";
const RANGE_FN: &str = "session::messages-range";
pub const MAX_LIMIT: u64 = 50;
pub const MIN_CHARS: u64 = 200;
pub const MAX_CHARS: u64 = 20_000;
/// All texts of one answer together. A long page gets shorter texts, each
/// with the place it goes on, never fewer messages.
const PAGE_CHARS: usize = 100_000;
/// The calls one row names; the rest are counted.
const MAX_CALLS: usize = 20;
/// The rows of one answer. A run of calls counts as one step however long it
/// is; the oldest rows beyond this are counted.
const MAX_ROWS: usize = 200;
/// How the ids of notifications begin.
const NOTIFICATION_IDS: [&str; 9] = [
    "e_fire_",
    "e_notify_",
    "e_expire_",
    "e_stalespawn_",
    "e_claimfail_",
    "e_condfail_",
    "e_trigfired_",
    "e_trigexpired_",
    "e_trigstale_",
];
/// How the origin of a message says that the harness wrote it itself: something
/// happened, the skills changed, an answer had the wrong form, a turn goes on.
const OWN_MARKS: [&str; 6] = [
    "notification",
    "observer_fired",
    "trigger_fired",
    "skill_update",
    "validation",
    "resume",
];
/// How it says who else spoke to the agent: whoever gave a sub-agent its task, or
/// a person aloud. A message without an origin is shown as it is.
const SENDER_MARKS: [&str; 2] = ["spawn", "spoken"];
/// Longest label of a call and name of a file.
const MAX_LABEL: usize = 200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadArgs {
    chat_id: String,
    limit: Option<u64>,
    before: Option<String>,
    entry_id: Option<String>,
    text_offset: Option<u64>,
    max_chars: Option<u64>,
}

pub async fn read<B: Bus, M: May>(env: &Env<'_, B, M>, args: ReadArgs) -> Result<Value, String> {
    let bus = env.bus;
    let limit = within("limit", args.limit, 20, 1, MAX_LIMIT)?;
    let max_chars = within("max_chars", args.max_chars, 4000, MIN_CHARS, MAX_CHARS)? as usize;
    if args.entry_id.is_some() && args.before.is_some() {
        return Err("pass entry_id or before, not both".into());
    }
    if args.entry_id.is_none() && args.text_offset.is_some() {
        return Err("text_offset needs the entry_id of the message to go on with".into());
    }
    let chat = Records::new(bus)
        .open(env.may, &args.chat_id, Access::Read)
        .await?;
    let (from, end) = place(args.before.as_deref());
    let (function_id, query) = match &args.entry_id {
        Some(entry_id) => (
            RANGE_FN,
            json!({ "session_id": chat.id, "entry_ids": [entry_id], "include_image_data": false }),
        ),
        None => {
            let mut query = json!({
                "session_id": chat.id,
                "limit": limit,
                "include_custom": false,
                "include_image_data": false,
            });
            if let Some(from) = from {
                query["until_entry_id"] = json!(from);
            }
            if let Some(end) = end {
                query["before_entry_id"] = json!(end);
            }
            (TAIL_FN, query)
        }
    };
    let page = ask(bus, "session-manager", function_id, query).await?;
    let items = page["messages"].as_array().cloned().unwrap_or_default();
    let mut rows = rows(&items);
    if let Some(from) = from {
        let shown = rows.iter().position(|row| row.entry_id == from);
        rows.truncate(shown.ok_or("this chat has changed: read it again from its end")?);
    }
    let left_out = rows.len().saturating_sub(MAX_ROWS);
    rows.drain(..left_out);
    if args.entry_id.is_some() && rows.is_empty() {
        return Err("this chat has no message to read with that entry_id".into());
    }
    let offset = args.text_offset.unwrap_or(0) as usize;
    let each = max_chars.min(PAGE_CHARS / rows.len().max(1));
    let mut out = json!({
        "chat_id": chat.id,
        "title": chat.title,
        "messages": rows.into_iter().map(|row| row.show(offset, each)).collect::<Vec<_>>(),
    });
    if left_out > 0 {
        out["left_out"] = json!(left_out);
        let first = out["messages"][0]["entry_id"].as_str().unwrap_or_default();
        out["older"] = json!(format!("{first}|{}", end.unwrap_or_default()));
    } else if page["has_more"] == true
        && let Some(oldest) = page["oldest_entry_id"].as_str()
    {
        out["older"] = json!(oldest);
    }
    Ok(out)
}

/// Where the page before one goes on: `session-manager` pages by whole steps,
/// and one that was shown in part goes on inside. `older` is then the first
/// message shown and the end of the page it was on, as `entry|end`. No entry's
/// id has a `|`.
fn place(before: Option<&str>) -> (Option<&str>, Option<&str>) {
    match before.map(|before| before.split_once('|').ok_or(before)) {
        None => (None, None),
        Some(Err(end)) => (None, Some(end)),
        Some(Ok((from, end))) => (Some(from), Some(end).filter(|end| !end.is_empty())),
    }
}

/// The last thing the agent wrote after the last message to it, also when that
/// one has no text.
pub async fn last_reply<B: Bus>(bus: &B, chat_id: &str) -> Option<String> {
    let query = json!({
        "session_id": chat_id,
        "limit": 5,
        "include_custom": false,
        "include_image_data": false,
    });
    let page = ask(bus, "session-manager", TAIL_FN, query).await.ok()?;
    let items = page["messages"].as_array()?;
    let to_it = items
        .iter()
        .rposition(|item| item["message"]["role"] == "user");
    rows(&items[to_it.map_or(0, |at| at + 1)..])
        .into_iter()
        .rev()
        .map(|row| row.text)
        .find(|text| !text.is_empty())
}

#[derive(Default)]
struct Row {
    entry_id: String,
    role: String,
    timestamp: Value,
    text: String,
    files: Vec<Value>,
    calls: Vec<Value>,
    /// Calls beyond [`MAX_CALLS`].
    more_calls: usize,
    /// Why the model's answer failed.
    error: Option<String>,
    still_writing: bool,
}

impl Row {
    fn only_calls(&self) -> bool {
        self.role == "assistant"
            && self.text.is_empty()
            && self.files.is_empty()
            && self.error.is_none()
            && !self.still_writing
            && !self.calls.is_empty()
    }

    fn add_calls(&mut self, calls: Vec<Value>, more: usize) {
        self.more_calls += more;
        for call in calls {
            if self.calls.len() < MAX_CALLS {
                self.calls.push(call);
            } else {
                self.more_calls += 1;
            }
        }
    }

    fn show(self, offset: usize, max: usize) -> Value {
        let mut out = json!({
            "entry_id": self.entry_id,
            "role": self.role,
            "timestamp": self.timestamp,
        });
        if !self.text.is_empty() {
            let total = self.text.chars().count();
            let text: String = self.text.chars().skip(offset).take(max).collect();
            let end = offset.saturating_add(max);
            out["text"] = json!(text);
            if end < total {
                out["next_text_offset"] = json!(end);
            }
        }
        if !self.files.is_empty() {
            out["files"] = json!(self.files);
        }
        if !self.calls.is_empty() {
            out["calls"] = json!(self.calls);
        }
        if self.more_calls > 0 {
            out["more_calls"] = json!(self.more_calls);
        }
        if let Some(error) = self.error {
            out["error"] = json!(error);
        }
        if self.still_writing {
            out["still_writing"] = json!(true);
        }
        out
    }
}

/// The messages of person and agent, and that a notification came: its text
/// can hold a call's input or output, so it stays out. A result becomes a yes or no on its call,
/// thinking and results' content are left out, and calls in a row share one.
fn rows(items: &[Value]) -> Vec<Row> {
    let worked: HashMap<&str, bool> = items
        .iter()
        .map(|item| &item["message"])
        .filter(|message| message["role"] == "function_result")
        .filter_map(|message| {
            let id = message["function_call_id"].as_str()?;
            Some((id, message["is_error"] != true))
        })
        .collect();
    let mut rows: Vec<Row> = Vec::new();
    for item in items {
        let message = &item["message"];
        let role = match message["role"].as_str() {
            Some(role @ ("user" | "assistant")) => role,
            _ => continue,
        };
        let mut row = Row {
            entry_id: item["entry_id"].as_str().unwrap_or_default().into(),
            role: role.into(),
            timestamp: message["timestamp"].clone(),
            error: message["error_message"]
                .as_str()
                .map(|text| short(text, MAX_LABEL)),
            still_writing: message["streaming"] == true,
            ..Row::default()
        };
        let unsaid = match role {
            "user" if is_notification(item) => Some("notification"),
            "user" if !has_known_sender(item) => Some("iii"),
            _ => None,
        };
        if let Some(role) = unsaid {
            row.role = role.into();
            rows.push(row);
            continue;
        }
        for block in message["content"].as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("text") => {
                    let text = block["text"].as_str().unwrap_or_default();
                    if !row.text.is_empty() && !text.is_empty() {
                        row.text.push_str("\n\n");
                    }
                    row.text.push_str(text);
                }
                Some("file") => {
                    let name = block["name"].as_str().unwrap_or_default();
                    row.files.push(json!(short(name, MAX_LABEL)));
                }
                Some("image") => row.files.push(json!("image")),
                Some("function_call") => row.add_calls(vec![call(block, &worked)], 0),
                _ => {}
            }
        }
        if row.text.is_empty()
            && row.files.is_empty()
            && row.calls.is_empty()
            && row.error.is_none()
            && !row.still_writing
        {
            continue;
        }
        match rows.last_mut() {
            Some(last) if last.only_calls() && row.only_calls() => {
                last.add_calls(row.calls, row.more_calls);
            }
            _ => rows.push(row),
        }
    }
    rows
}

/// Whether the harness wrote this in the person's place, by the marks
/// session-manager's pagination knows, older transcripts' included.
pub(super) fn is_notification(item: &Value) -> bool {
    let id = item["entry_id"].as_str().unwrap_or_default();
    OWN_MARKS.iter().any(|flag| item["origin"][*flag] == true)
        || NOTIFICATION_IDS.iter().any(|prefix| id.starts_with(prefix))
}

/// Whether it is known who wrote this message to the agent. The words of any
/// other are not shown as a person's.
fn has_known_sender(item: &Value) -> bool {
    match &item["origin"] {
        Value::Null => true,
        origin => SENDER_MARKS.iter().any(|mark| !origin[*mark].is_null()),
    }
}

/// A call's name, the agent's own label for it, and whether it worked; never
/// its arguments.
fn call(block: &Value, worked: &HashMap<&str, bool>) -> Value {
    let arguments = &block["arguments"];
    // The harness's one wrapper tool (`agent_trigger` until 0.25) names the
    // real function inside.
    let wrapped = match block["function_id"].as_str() {
        Some("agent_call" | "agent_trigger") => arguments["function"].as_str(),
        _ => None,
    };
    let mut out = json!({
        "function": wrapped
            .or(block["function_id"].as_str())
            .map(|id| short(id, MAX_LABEL))
    });
    if wrapped.is_some()
        && let Some(description) = arguments["description"].as_str()
    {
        out["description"] = json!(short(description, MAX_LABEL));
    }
    if let Some(ok) = block["id"].as_str().and_then(|id| worked.get(id)) {
        out["worked"] = json!(ok);
    }
    out
}
