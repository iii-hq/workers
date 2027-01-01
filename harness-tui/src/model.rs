//! Wire types for what the TUI reads from the engine, and the transcript:
//! session-manager entries reconciled by revision, then folded into the
//! display items the chat view draws.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde_json::Value;

// ------------------------------------------------------------------ sessions

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SessionMeta {
    pub session_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub status_reason: Option<String>,
    /// `user`, `automation` or `e2e`; absent on records older than kinds,
    /// which session-manager reads back as `user`.
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub metadata: Value,
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default)]
    pub forked_from: Option<String>,
    #[serde(default)]
    pub message_count: Option<u64>,
}

impl SessionMeta {
    pub fn parent_id(&self) -> Option<&str> {
        self.metadata
            .get("parent_session_id")
            .and_then(Value::as_str)
    }

    pub fn root(&self) -> Option<&str> {
        self.metadata
            .pointer("/fs_scope/root")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
    }

    pub fn side_parent(&self) -> Option<&str> {
        self.metadata.get("side_chat_of").and_then(Value::as_str)
    }

    /// The model the session's last turn ran, as `provider::model`.
    pub fn model_key(&self) -> Option<&str> {
        self.metadata.get("model").and_then(Value::as_str)
    }

    pub fn display_title(&self) -> &str {
        let title = self.title.trim();
        if !title.is_empty() {
            return title;
        }
        self.metadata
            .pointer("/subagent_display/name")
            .and_then(Value::as_str)
            .unwrap_or(&self.session_id)
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct SessionList {
    #[serde(default)]
    pub sessions: Vec<SessionMeta>,
    /// Present when more pages remain.
    #[serde(default)]
    pub next_cursor: Option<String>,
}

// ------------------------------------------------------------------- entries

/// One row of the session's active path: exactly one of `message` / `custom`.
/// `elided` marks a placeholder inside a collapsed activity run of a tail
/// page; `session::messages-range` returns the full entry.
#[derive(Debug, Clone, Deserialize)]
pub struct Entry {
    pub entry_id: String,
    #[serde(default)]
    pub message: Option<Value>,
    #[serde(default)]
    pub custom: Option<Value>,
    #[serde(default)]
    pub elided: bool,
    #[serde(skip)]
    pub revision: u64,
}

impl Entry {
    /// A `session::on-message-added` / `-updated` event as an entry.
    pub fn from_event(event: &Value) -> Option<Self> {
        Some(Self {
            entry_id: event.get("entry_id")?.as_str()?.to_string(),
            message: event.get("message").filter(|m| !m.is_null()).cloned(),
            custom: event.get("custom").filter(|c| !c.is_null()).cloned(),
            elided: false,
            revision: event.get("revision").and_then(Value::as_u64).unwrap_or(0),
        })
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct TailPage {
    #[serde(default)]
    pub has_more: bool,
    #[serde(default)]
    pub messages: Vec<Entry>,
}

/// Entries from a `session::messages-range` answer, whatever the list is
/// called.
pub fn entries_from(value: &Value) -> Vec<Entry> {
    ["messages", "entries", "items"]
        .iter()
        .find_map(|key| value.get(*key))
        .and_then(|list| serde_json::from_value(list.clone()).ok())
        .unwrap_or_default()
}

/// The conversation as session-manager holds it. Delivery is at-least-once
/// and unordered, so updates reconcile by keeping the highest revision.
#[derive(Debug, Default)]
pub struct Transcript {
    pub session_id: String,
    entries: Vec<Entry>,
    index: HashMap<String, usize>,
    pub has_more: bool,
    pub loaded: bool,
    pub loading_older: bool,
    /// Bumped on every change, so views can cache what they draw.
    pub version: u64,
}

impl Transcript {
    pub fn new(session_id: &str) -> Self {
        Self {
            session_id: session_id.to_string(),
            ..Self::default()
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn has_image(&self, entry_id: &str) -> bool {
        self.index
            .get(entry_id)
            .and_then(|&i| self.entries[i].message.as_ref())
            .is_some_and(|m| {
                blocks(m).iter().any(|b| {
                    b["type"] == "image"
                        || b["type"] == "file"
                            && b["mime"]
                                .as_str()
                                .is_some_and(|mime| mime.starts_with("image/"))
                })
            })
    }

    /// A function result or a user message starts another wait for assistant text.
    pub fn has_reply_text(&self) -> bool {
        self.entries
            .iter()
            .rev()
            .filter_map(|e| e.message.as_ref())
            .find_map(|message| match role(message) {
                "user" | "function_result" => Some(false),
                "assistant" => Some(blocks(message).iter().any(|block| {
                    str_of(block, "type") == "text" && !str_of(block, "text").trim().is_empty()
                })),
                _ => None,
            })
            .unwrap_or(false)
    }

    pub fn oldest_id(&self) -> Option<&str> {
        self.entries.first().map(|e| e.entry_id.as_str())
    }

    /// The newest page (`older: false`) or an older one, prepended.
    pub fn load_page(&mut self, page: TailPage, older: bool) {
        if older {
            let mut fresh: Vec<Entry> = page
                .messages
                .into_iter()
                .filter(|e| !self.index.contains_key(&e.entry_id))
                .collect();
            fresh.append(&mut self.entries);
            self.entries = fresh;
        } else {
            // Live events can land before the page: keep the ones it lacks,
            // and a revisioned live copy of one it has. Once the subscription
            // exists, events are the newer source.
            let in_page: HashSet<&str> =
                page.messages.iter().map(|e| e.entry_id.as_str()).collect();
            let mut newer: HashMap<String, Entry> = HashMap::new();
            let mut extra = Vec::new();
            for entry in self.entries.drain(..) {
                if !in_page.contains(entry.entry_id.as_str()) {
                    extra.push(entry);
                } else if entry.revision > 0 {
                    newer.insert(entry.entry_id.clone(), entry);
                }
            }
            let mut entries: Vec<Entry> = page
                .messages
                .into_iter()
                .map(|e| newer.remove(&e.entry_id).unwrap_or(e))
                .collect();
            entries.extend(extra);
            self.entries = entries;
        }
        self.has_more = page.has_more;
        self.loaded = true;
        self.loading_older = false;
        self.reindex();
    }

    /// Full copies of entries a tail page elided. A slot a live event filled
    /// meanwhile keeps the event's content.
    pub fn replace_entries(&mut self, entries: Vec<Entry>) {
        for entry in entries {
            if let Some(&i) = self.index.get(&entry.entry_id)
                && self.entries[i].elided
            {
                let revision = self.entries[i].revision;
                self.entries[i] = Entry { revision, ..entry };
            }
        }
        self.version += 1;
    }

    /// Apply a live `message-added` / `message-updated` event.
    pub fn upsert(&mut self, entry: Entry) {
        match self.index.get(&entry.entry_id) {
            Some(&i) => {
                if entry.revision < self.entries[i].revision {
                    return;
                }
                self.entries[i] = entry;
            }
            None => {
                self.index
                    .insert(entry.entry_id.clone(), self.entries.len());
                self.entries.push(entry);
            }
        }
        self.version += 1;
    }

    fn reindex(&mut self) {
        self.index = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.entry_id.clone(), i))
            .collect();
        self.version += 1;
    }
}

// --------------------------------------------------------- message helpers

pub fn role(message: &Value) -> &str {
    message.get("role").and_then(Value::as_str).unwrap_or("")
}

pub fn blocks(message: &Value) -> &[Value] {
    message
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Every text block of a content list, joined.
pub fn content_text(content: &[Value]) -> String {
    content
        .iter()
        .filter(|b| str_of(b, "type") == "text")
        .map(|b| str_of(b, "text"))
        .collect::<Vec<_>>()
        .join("\n")
}

// --------------------------------------------------------------- display

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub enum Item {
    User {
        key: String,
        text: String,
        chips: Vec<String>,
    },
    Text {
        key: String,
        text: String,
    },
    Thinking {
        key: String,
        text: String,
    },
    Call(Box<CallView>),
    /// Consecutive lookups and shell commands share a stable activity row.
    Group {
        key: String,
        calls: Vec<CallView>,
    },
    Notice {
        key: String,
        /// The persisted entry it reports on. A stop notice's key is
        /// `<entry>#stop`, apart from the reply's own text block.
        entry_id: String,
        text: String,
        tone: Tone,
    },
}

impl Item {
    pub fn calls(&self) -> &[CallView] {
        match self {
            Self::Call(call) => std::slice::from_ref(call),
            Self::Group { calls, .. } => calls,
            _ => &[],
        }
    }

    pub fn key(&self) -> &str {
        match self {
            Self::User { key, .. }
            | Self::Text { key, .. }
            | Self::Thinking { key, .. }
            | Self::Notice { key, .. }
            | Self::Group { key, .. } => key,
            Self::Call(call) => &call.key,
        }
    }

    pub fn entry_id(&self) -> &str {
        match self {
            Self::Call(call) => &call.entry_id,
            Self::Group { calls, key } => calls.first().map_or(key.as_str(), |c| &c.entry_id),
            Self::Text { key, .. } | Self::Thinking { key, .. } => {
                key.rsplit_once('#').map_or(key.as_str(), |(id, _)| id)
            }
            Self::Notice { entry_id, .. } => entry_id,
            _ => self.key(),
        }
    }

    pub fn contains_entry(&self, id: &str) -> bool {
        let matches = |call: &CallView| {
            call.entry_id == id || call.result.as_ref().is_some_and(|r| r.entry_id == id)
        };
        match self {
            Self::Call(call) => matches(call),
            Self::Group { calls, .. } => calls.iter().any(matches),
            _ => self.entry_id() == id,
        }
    }

    /// Whether Enter on it toggles a detail view.
    pub fn expandable(&self) -> bool {
        matches!(
            self,
            Self::Thinking { .. } | Self::Call(_) | Self::Group { .. }
        )
    }

    /// Entries a tail page elided that the details need.
    pub fn elided_entries(&self) -> Vec<String> {
        match self {
            Self::Call(call) => call.elided_entries(),
            Self::Group { calls, .. } => calls.iter().flat_map(CallView::elided_entries).collect(),
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallStatus {
    Running,
    Ok,
    Error,
}

#[derive(Debug, Clone)]
pub struct CallView {
    /// The function_call id.
    pub key: String,
    /// The assistant entry that holds the call.
    pub entry_id: String,
    /// The function actually called: `agent_call` is unwrapped.
    pub function_id: String,
    pub description: Option<String>,
    pub arguments: Value,
    pub elided: bool,
    pub result: Option<CallResult>,
}

#[derive(Debug, Clone)]
pub struct CallResult {
    pub entry_id: String,
    pub is_error: bool,
    pub text: String,
    pub details: Value,
    pub elided: bool,
}

impl CallView {
    fn new(entry_id: &str, block: &Value, elided: bool) -> Self {
        let raw_id = str_of(block, "function_id");
        let arguments = block.get("arguments").cloned().unwrap_or(Value::Null);
        let (function_id, description, arguments) = if raw_id == "agent_call" {
            (
                str_of(&arguments, "function").to_string(),
                arguments
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                arguments.get("payload").cloned().unwrap_or(Value::Null),
            )
        } else {
            (raw_id.to_string(), None, arguments)
        };
        Self {
            key: str_of(block, "id").to_string(),
            entry_id: entry_id.to_string(),
            function_id,
            description,
            arguments,
            elided,
            result: None,
        }
    }

    pub fn status(&self) -> CallStatus {
        match &self.result {
            None => CallStatus::Running,
            Some(r) if r.is_error => CallStatus::Error,
            Some(_) => CallStatus::Ok,
        }
    }

    /// Entries to fetch whole before the details can be shown.
    pub fn elided_entries(&self) -> Vec<String> {
        let mut ids = Vec::new();
        if self.elided {
            ids.push(self.entry_id.clone());
        }
        if let Some(result) = self.result.as_ref().filter(|r| r.elided) {
            ids.push(result.entry_id.clone());
        }
        ids
    }

    /// The child session a `harness::spawn` call started.
    pub fn child_session(&self) -> Option<String> {
        if self.function_id != "harness::spawn" {
            return None;
        }
        let result = self.result.as_ref()?;
        let from_details = result
            .details
            .get("child_session_id")
            .and_then(Value::as_str);
        if let Some(id) = from_details {
            return Some(id.to_string());
        }
        serde_json::from_str::<Value>(&result.text)
            .ok()
            .and_then(|v| {
                v.get("child_session_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
    }
}

/// The result shown for a call its turn left behind.
const NOT_RUN: &str = "not run: the turn moved on before this call";
/// The result shown for a call of the last turn once that turn is over.
const NOT_RUN_ENDED: &str = "not run: the turn ended before this call";

/// Fold entries into display items: results attach to their calls, custom
/// entries become notices. `turn_active` says whether the session is
/// running a turn: when it is not, a call of the latest assistant entry
/// that has no result will never get one either.
pub fn build_items(entries: &[Entry], turn_active: bool) -> Vec<Item> {
    let mut results: HashMap<&str, CallResult> = HashMap::new();
    for entry in entries {
        let Some(message) = &entry.message else {
            continue;
        };
        if role(message) == "function_result" {
            let content = blocks(message);
            results.insert(
                str_of(message, "function_call_id"),
                CallResult {
                    entry_id: entry.entry_id.clone(),
                    is_error: message
                        .get("is_error")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    text: content_text(content),
                    details: message.get("details").cloned().unwrap_or(Value::Null),
                    elided: entry.elided,
                },
            );
        }
    }

    // A call still without a result when the conversation already went on
    // never ran: its turn was stopped or failed first. For most entries a
    // later user or assistant message means that; the latest assistant
    // entry's calls can still be running, until a user message follows it
    // (a new turn, even while that one is active).
    let role_is = |entry: &Entry, roles: &[&str]| {
        entry
            .message
            .as_ref()
            .is_some_and(|m| roles.contains(&role(m)))
    };
    let latest_assistant = entries.iter().rposition(|e| role_is(e, &["assistant"]));
    let mut moved_on = vec![false; entries.len()];
    let (mut later_message, mut later_user) = (false, false);
    for (i, entry) in entries.iter().enumerate().rev() {
        moved_on[i] = if Some(i) == latest_assistant {
            later_user
        } else {
            later_message
        };
        later_message |= role_is(entry, &["user", "assistant"]);
        later_user |= role_is(entry, &["user"]);
    }

    let mut items = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if let Some(custom) = &entry.custom {
            let data = custom.get("data").unwrap_or(&Value::Null);
            items.extend(custom_item(
                &entry.entry_id,
                str_of(custom, "custom_type"),
                data,
                "",
            ));
            continue;
        }
        let Some(message) = &entry.message else {
            continue;
        };
        match role(message) {
            "user" => items.push(user_item(&entry.entry_id, message)),
            "assistant" => {
                let first_item = items.len();
                for (i, block) in blocks(message).iter().enumerate() {
                    let key = format!("{}#{i}", entry.entry_id);
                    match str_of(block, "type") {
                        "text" if !str_of(block, "text").trim().is_empty() => {
                            items.push(Item::Text {
                                key,
                                text: str_of(block, "text").to_string(),
                            });
                        }
                        "thinking" if !str_of(block, "text").trim().is_empty() => {
                            items.push(Item::Thinking {
                                key,
                                text: str_of(block, "text").to_string(),
                            });
                        }
                        "function_call" => {
                            let mut call = CallView::new(&entry.entry_id, block, entry.elided);
                            call.result = results.get(call.key.as_str()).cloned();
                            let not_run = if moved_on[index] {
                                Some(NOT_RUN)
                            } else if !turn_active && Some(index) == latest_assistant {
                                Some(NOT_RUN_ENDED)
                            } else {
                                None
                            };
                            if call.result.is_none()
                                && let Some(text) = not_run
                            {
                                call.result = Some(CallResult {
                                    entry_id: String::new(),
                                    is_error: true,
                                    text: text.to_string(),
                                    details: Value::Null,
                                    elided: false,
                                });
                            }
                            items.push(Item::Call(Box::new(call)));
                        }
                        _ => {}
                    }
                }
                // Give an attachment-only reply a destination for the artifacts panel.
                if items.len() == first_item {
                    let names: Vec<_> = blocks(message)
                        .iter()
                        .filter_map(|b| match str_of(b, "type") {
                            "image" => Some("Image"),
                            "file" => Some(b["name"].as_str().unwrap_or("File")),
                            _ => None,
                        })
                        .collect();
                    if !names.is_empty() {
                        items.push(Item::Notice {
                            key: entry.entry_id.clone(),
                            entry_id: entry.entry_id.clone(),
                            text: names.join(" · "),
                            tone: Tone::Info,
                        });
                    }
                }
                if let Some(notice) = stop_notice(&entry.entry_id, message) {
                    items.push(notice);
                }
            }
            "custom" => {
                let fallback = message
                    .get("display")
                    .and_then(Value::as_str)
                    .map_or_else(|| content_text(blocks(message)), str::to_string);
                let data = message.get("details").unwrap_or(&Value::Null);
                items.extend(custom_item(
                    &entry.entry_id,
                    str_of(message, "custom_type"),
                    data,
                    &fallback,
                ));
            }
            _ => {}
        }
    }
    group_activity(items)
}

/// Fold consecutive lookups and shell commands into one expandable activity.
fn group_activity(items: Vec<Item>) -> Vec<Item> {
    fn flush(run: &mut Vec<CallView>, out: &mut Vec<Item>) {
        match run.len() {
            0 => {}
            1 => out.extend(run.drain(..).map(|call| Item::Call(Box::new(call)))),
            _ => out.push(Item::Group {
                key: run[0].key.clone(),
                calls: std::mem::take(run),
            }),
        }
    }
    let mut out = Vec::with_capacity(items.len());
    let mut run = Vec::new();
    for item in items {
        match item {
            Item::Call(call)
                if crate::present::is_exploration(&call.function_id)
                    || call.function_id == "shell::exec" =>
            {
                run.push(*call)
            }
            other => {
                flush(&mut run, &mut out);
                out.push(other);
            }
        }
    }
    flush(&mut run, &mut out);
    out
}

fn join_label(label: &str, text: &str) -> String {
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    match (label.is_empty(), first.is_empty()) {
        (false, false) => format!("{label}: {first}"),
        (false, true) => label.to_string(),
        (true, _) => first.to_string(),
    }
}

fn user_item(entry_id: &str, message: &Value) -> Item {
    if let Some(text) = message.get("content").and_then(Value::as_str) {
        return Item::User {
            key: entry_id.to_string(),
            text: text.to_string(),
            chips: Vec::new(),
        };
    }
    let mut text = String::new();
    let mut chips = Vec::new();
    for block in blocks(message) {
        match str_of(block, "type") {
            "text" => {
                let body = str_of(block, "text");
                if text.is_empty() {
                    text = body.to_string();
                } else if let Some(id) = skill_block_id(body) {
                    chips.push(format!("/skill:{id}"));
                } else {
                    chips.push("attachment".to_string());
                }
            }
            "file" => chips.push(str_of(block, "name").to_string()),
            "image" => chips.push("image".to_string()),
            _ => {}
        }
    }
    Item::User {
        key: entry_id.to_string(),
        text,
        chips,
    }
}

fn skill_block_id(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("<skill id=\"")?;
    rest.split('"').next()
}

/// A typed custom record as a notice, the way the console maps them:
/// harness bookkeeping renders nothing, model notes render one quiet line.
fn custom_item(entry_id: &str, kind: &str, data: &Value, fallback: &str) -> Option<Item> {
    let field = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or("");
    let detail = ["message", "reason", "text", "summary"]
        .iter()
        .map(|k| field(k))
        .find(|s| !s.trim().is_empty())
        .unwrap_or(fallback);
    let (text, tone) = match kind {
        "message_order" | "runtime_context" => return None,
        "model_notice" => {
            let note = field("text").trim_start();
            let hidden = note.is_empty()
                || matches!(
                    data.get("kind").and_then(Value::as_str),
                    // The chat's own line of the handover says it.
                    Some("registry-changed" | "earlier_conversation")
                )
                || note.starts_with("<mention_providers>")
                || note.starts_with("<mentions>");
            if hidden {
                return None;
            }
            let label = note
                .strip_prefix('<')
                .and_then(|rest| rest.split(|c: char| c == '>' || c.is_whitespace()).next())
                .filter(|tag| !tag.is_empty())
                .map(|tag| tag.replace(['-', '_'], " "))
                .or_else(|| data.get("kind").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_else(|| "note".to_string());
            (format!("note to the model · {label}"), Tone::Info)
        }
        "compaction" => ("conversation compacted".to_string(), Tone::Info),
        "error" => (join_label("the turn failed", detail), Tone::Error),
        "notice" => (join_label("notice", detail), Tone::Warn),
        // Another chat stopped the turn. The notice before it says that much;
        // this one adds which.
        "turn_stopped" => {
            let title = data["stopped_by"]["title"].as_str()?.lines().next()?.trim();
            if title.is_empty() {
                return None;
            }
            (format!("stopped by the chat “{title}”"), Tone::Warn)
        }
        // The entry says it in a sentence of its own; one of before only names
        // the two agents.
        "harness_switch" | "harness_switch_failed" => {
            let said = field("message");
            let text = if said.trim().is_empty() {
                format!("Handed over from {} to {}", field("from"), field("to"))
            } else {
                said.to_string()
            };
            let failed = data.get("state").and_then(Value::as_str) == Some("failed");
            (text, if failed { Tone::Warn } else { Tone::Info })
        }
        other => (join_label(other, detail), Tone::Info),
    };
    Some(Item::Notice {
        key: entry_id.to_string(),
        entry_id: entry_id.to_string(),
        text,
        tone,
    })
}

fn stop_notice(entry_id: &str, message: &Value) -> Option<Item> {
    let (text, tone) = match str_of(message, "stop_reason") {
        "error" => {
            let why = str_of(message, "error_message");
            let text = if why.is_empty() {
                "generation failed".to_string()
            } else {
                format!("generation failed: {why}")
            };
            (text, Tone::Error)
        }
        "aborted" => ("turn interrupted".to_string(), Tone::Warn),
        "length" => ("response cut at the token limit".to_string(), Tone::Warn),
        _ => return None,
    };
    Some(Item::Notice {
        key: format!("{entry_id}#stop"),
        entry_id: entry_id.to_string(),
        text,
        tone,
    })
}

// ------------------------------------------------------------- harness::ask

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskOption {
    pub label: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskQuestion {
    pub header: String,
    pub question: String,
    pub multi_select: bool,
    pub options: Vec<AskOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskLookup {
    Ready {
        call_id: String,
        questions: Vec<AskQuestion>,
    },
    /// The call was elided from the tail page: fetch these entries first.
    NeedsFetch(Vec<String>),
}

/// The `harness::ask` card still waiting for the person: the last ask call
/// with no user message after it.
pub fn pending_ask(items: &[Item]) -> Option<AskLookup> {
    let (index, call) = items
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, item)| match item {
            Item::Call(call) if call.function_id == "harness::ask" => Some((i, call)),
            _ => None,
        })?;
    if items[index..]
        .iter()
        .any(|item| matches!(item, Item::User { .. }))
    {
        return None;
    }
    if call.elided {
        return Some(AskLookup::NeedsFetch(call.elided_entries()));
    }
    // A failed ask showed the person nothing to answer.
    if call.result.as_ref().is_some_and(|r| r.is_error) {
        return None;
    }
    let questions = parse_questions(&call.arguments);
    if questions.is_empty() {
        return None;
    }
    Some(AskLookup::Ready {
        call_id: call.key.clone(),
        questions,
    })
}

fn parse_questions(arguments: &Value) -> Vec<AskQuestion> {
    let Some(list) = arguments.get("questions").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .map(|q| AskQuestion {
            header: str_of(q, "header").to_string(),
            question: str_of(q, "question").to_string(),
            multi_select: q
                .get("multi_select")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            options: q
                .get("options")
                .and_then(Value::as_array)
                .map(|options| {
                    options
                        .iter()
                        .map(|o| AskOption {
                            label: str_of(o, "label").to_string(),
                            description: o
                                .get("description")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect()
}

// ------------------------------------------------------------- catalogs

#[derive(Debug, Clone, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub provider: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub context_window: Option<u64>,
}

impl ModelInfo {
    pub fn key(&self) -> String {
        format!("{}::{}", self.provider, self.id)
    }

    pub fn label(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProviderInfo {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub credential_env_var: Option<String>,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub default_model: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AgentInfo {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub logo: Option<String>,
}

impl AgentInfo {
    pub fn label(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.id
        } else {
            &self.name
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SkillInfo {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TreeNode {
    pub session_id: String,
    #[serde(default)]
    pub depth: usize,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct StatusReport {
    #[serde(default)]
    pub queued: Vec<QueuedMessage>,
    #[serde(default)]
    pub context: Option<ContextReport>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QueuedMessage {
    #[serde(default)]
    pub entry_id: String,
    #[serde(default)]
    pub message: Value,
    #[serde(default)]
    pub channel: Option<String>,
}

impl QueuedMessage {
    pub fn text(&self) -> String {
        if let Some(text) = self.message.as_str() {
            return text.to_string();
        }
        content_text(blocks(&self.message))
    }

    /// The image blocks of the message, in order, as (mime, base64 data):
    /// its text names them by placeholder, and an edit must keep them.
    pub fn image_blocks(&self) -> Vec<(&str, &str)> {
        blocks(&self.message)
            .iter()
            .filter(|b| str_of(b, "type") == "image")
            .filter_map(|b| {
                let mime = b.get("mime")?.as_str()?;
                let data = b.get("data")?.as_str()?;
                Some((mime, data))
            })
            .collect()
    }

    /// Typed by a person (or a client acting as one), so removable.
    pub fn is_direct(&self) -> bool {
        self.channel.as_deref().is_none_or(|c| c == "direct")
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct ContextReport {
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub usable: u64,
}

/// What a call held for folder access asks for.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AccessRequest {
    /// The folder an allow opens to the call.
    #[serde(default)]
    pub requested_root: String,
}

/// A function call held by approval-gate until a person decides.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Approval {
    pub session_id: String,
    pub function_call_id: String,
    #[serde(default)]
    pub function_id: String,
    /// As approval-gate passes them on: values under known credential names
    /// hidden, long ones cut.
    #[serde(default, alias = "args", alias = "arguments_excerpt")]
    pub arguments: Value,
    /// The engine namespace the call runs in.
    #[serde(default)]
    pub namespace: Option<String>,
    /// Where a call that names no namespace runs.
    #[serde(default)]
    pub implicit_namespace: Option<String>,
    /// `function`, or `filesystem_access` for a call that reached a folder
    /// outside the ones it may use. An older gate sends none.
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub access_request: Option<AccessRequest>,
    #[serde(default)]
    pub pending_at: i64,
}

impl Approval {
    /// The namespace of a call held for another one than a call that names
    /// none runs in: the person must see it, and the decision must name it.
    pub fn other_namespace(&self) -> Option<&str> {
        let namespace = self.namespace.as_deref();
        namespace.filter(|_| self.namespace != self.implicit_namespace)
    }

    /// An allow gives more than the call itself: a folder, or something this
    /// client does not know.
    pub fn asks_for_access(&self) -> bool {
        !matches!(self.kind.as_deref(), None | Some("function"))
    }

    /// The folder an allow opens to the call.
    pub fn folder(&self) -> Option<&str> {
        let request = self.access_request.as_ref()?;
        let folder = request.requested_root.as_str();
        (self.kind.as_deref() == Some("filesystem_access") && !folder.is_empty()).then_some(folder)
    }

    /// What the person must have seen in full before an allow counts, a line
    /// each: where the call runs, when that is not the usual place, and the
    /// folder it opens.
    pub fn target(&self) -> Vec<String> {
        let namespace = self
            .other_namespace()
            .map(|n| format!("runs in the namespace {}", visible(n)));
        let folder = match self.folder() {
            Some(folder) => Some(format!("opens the folder {}", visible(folder))),
            None if self.asks_for_access() => {
                Some("asks for access this client can't show: decide in the console".to_string())
            }
            None => None,
        };
        namespace.into_iter().chain(folder).collect()
    }
}

/// `text` with each character that is not seen, or that moves the others,
/// written out: a name must not look like another one.
fn visible(text: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let mut out = String::new();
    for c in text.chars() {
        match hidden(c) {
            true => out.extend(c.escape_unicode()),
            false => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A record as `approval::list-pending` and `on-pending-created` give it.
    #[test]
    fn a_held_call_keeps_its_arguments_and_the_namespace_it_runs_in() {
        let held = |namespace: &str| -> Approval {
            serde_json::from_value(json!({
                "session_id": "s", "turn_id": "t", "function_call_id": "c",
                "function_id": "shell::exec", "namespace": namespace, "implicit_namespace": "default",
                "arguments_excerpt": { "command": "rm", "args": ["-r", "build"] },
                "pending_at": 1, "depth": 0, "kind": "function", "status": "pending",
            }))
            .unwrap()
        };
        assert_eq!(held("default").arguments["args"][1], "build");
        assert_eq!(held("default").other_namespace(), None);
        assert_eq!(held("laptop").other_namespace(), Some("laptop"));
        assert!(held("default").target().is_empty());
    }

    #[test]
    fn a_call_held_for_a_folder_names_it() {
        let held = |kind: &str, root: &str| -> Approval {
            serde_json::from_value(json!({
                "session_id": "s", "function_call_id": "c", "function_id": "shell::exec",
                "namespace": "laptop", "implicit_namespace": "default", "kind": kind,
                "access_request": { "requested_root": root, "attempted_path": "x", "error_code": "S215" },
            }))
            .unwrap()
        };
        let folder = held("filesystem_access", "/srv/data");
        assert_eq!(
            folder.target(),
            ["runs in the namespace laptop", "opens the folder /srv/data"]
        );
        // A name that would read as another one is written out.
        let odd = held("filesystem_access", "/srv/\u{202e}atad\n");
        assert_eq!(odd.target()[1], "opens the folder /srv/\\u{202e}atad\\u{a}");
        for unknown in [held("filesystem_access", ""), held("later", "/srv/data")] {
            assert!(unknown.asks_for_access() && unknown.folder().is_none());
            assert!(unknown.target()[1].contains("decide in the console"));
        }
    }

    #[test]
    fn an_image_only_reply_has_a_visible_source_for_artifacts() {
        let received = entry(
            "e-photo",
            json!({"role":"assistant","content":[{"type":"image","mime":"image/png"}]}),
        );
        let items = build_items(&[received], false);
        assert!(items.iter().any(|i| i.contains_entry("e-photo")));
    }

    #[test]
    fn a_stop_notice_keeps_its_entry_id_apart_from_its_key() {
        let stopped = entry(
            "e1",
            json!({"role":"assistant","stop_reason":"aborted","content":[{"type":"text","text":"half"}]}),
        );
        let items = build_items(&[stopped], false);
        let notice = items.iter().find(|i| matches!(i, Item::Notice { .. }));
        assert_eq!(
            notice.map(|n| (n.key(), n.entry_id())),
            Some(("e1#stop", "e1"))
        );
    }

    /// Prevents: a bare `harness_switch` in the chat, and a move that failed
    /// read as one that went well.
    #[test]
    fn a_handover_reads_as_a_sentence() {
        let shown = |entry: Entry| match build_items(&[entry], false).as_slice() {
            [Item::Notice { text, tone, .. }] => (text.clone(), *tone),
            other => panic!("one notice, not {} items", other.len()),
        };
        let mut old = entry("e1", Value::Null);
        old.message = None;
        old.custom = Some(json!({"custom_type": "harness_switch",
            "data": {"from": "acp-codex", "to": "acp-opencode"}}));
        assert_eq!(
            shown(old),
            (
                "Handed over from acp-codex to acp-opencode".to_string(),
                Tone::Info
            )
        );
        for (kind, state, tone) in [
            ("harness_switch", "handing_over", Tone::Info),
            ("harness_switch", "done", Tone::Info),
            ("harness_switch", "failed", Tone::Warn),
            ("harness_switch_failed", "failed", Tone::Warn),
        ] {
            let said = "Handing over from Codex to OpenCode.";
            let message = json!({"role": "custom", "custom_type": kind,
                "content": [{"type": "text", "text": said}],
                "details": {"message": said, "from": "acp-codex", "to": "acp-opencode",
                    "state": state, "reason": "Two is signed out."}});
            assert_eq!(shown(entry("e2", message)), (said.to_string(), tone));
        }
    }

    /// Prevents: the whole earlier chat announced as a note below the line that
    /// says how much of it iii got.
    #[test]
    fn the_text_iii_got_of_another_agents_part_is_no_line_of_its_own() {
        let mut note = entry("e1", Value::Null);
        note.message = None;
        note.custom = Some(json!({"custom_type": "model_notice",
            "data": {"kind": "earlier_conversation", "text": "This is the earlier part."}}));
        assert!(build_items(&[note], false).is_empty());
    }

    #[test]
    fn a_turn_another_chat_stopped_names_that_chat() {
        let stopped = |stopped_by: Value| {
            let mut entry = entry("e_t1_stopped_by", Value::Null);
            entry.message = None;
            entry.custom = Some(json!({ "custom_type": "turn_stopped",
                "data": { "turn_id": "t1", "stopped_by": stopped_by } }));
            build_items(&[entry], false)
        };
        let named = json!({ "kind": "session", "session_id": "s_2", "title": "Fix login bug" });
        let items = stopped(named);
        let [Item::Notice { text, tone, .. }] = &items[..] else {
            panic!("one notice");
        };
        assert_eq!(text, "stopped by the chat “Fix login bug”");
        assert!(matches!(tone, Tone::Warn));
        // The notice before it already says all there is.
        let nameless = json!({ "kind": "session", "session_id": "s_2" });
        assert!(stopped(nameless).is_empty());
    }

    #[test]
    fn a_queued_message_keeps_its_image_blocks() {
        let queued = QueuedMessage {
            entry_id: "e1".to_string(),
            message: json!({ "role": "user", "content": [
                { "type": "text", "text": "see [Image #1]" },
                { "type": "image", "mime": "image/png", "data": "AAA" },
            ] }),
            channel: None,
        };
        assert_eq!(
            (queued.text(), queued.image_blocks()),
            ("see [Image #1]".to_string(), vec![("image/png", "AAA")])
        );
    }

    #[test]
    fn waiting_for_text_follows_the_latest_step_and_streamed_revisions() {
        let mut transcript = Transcript::new("s");
        let reply =
            |text: &str| json!({"role":"assistant","content":[{"type":"text","text":text}]});
        transcript.upsert(entry("history", reply("Previous response")));
        transcript.upsert(entry("u", json!({"role":"user","content":"new turn"})));
        assert!(!transcript.has_reply_text());
        transcript.upsert(entry(
            "a",
            json!({"role":"assistant","content":[{"type":"thinking","text":"thinking"}]}),
        ));
        assert!(!transcript.has_reply_text());
        transcript.upsert(entry("a", reply("First word")));
        assert!(transcript.has_reply_text());
        transcript.upsert(entry("r", json!({"role":"function_result","content":[]})));
        assert!(!transcript.has_reply_text());
    }

    fn entry(id: &str, message: Value) -> Entry {
        Entry {
            entry_id: id.to_string(),
            message: Some(message),
            custom: None,
            elided: false,
            revision: 0,
        }
    }

    fn ask_entries() -> Vec<Entry> {
        vec![
            entry(
                "u1",
                json!({"role": "user", "content": [{"type": "text", "text": "oi"}]}),
            ),
            entry(
                "a1",
                json!({"role": "assistant", "stop_reason": "end", "content": [
                    {"type": "function_call", "id": "c1", "function_id": "agent_call", "arguments": {
                        "function": "harness::ask", "description": "Perguntar",
                        "payload": {"questions": [{"header": "Stack", "question": "Qual?",
                            "options": [{"label": "Rust"}, {"label": "TS"}]}]}
                    }}
                ]}),
            ),
            entry(
                "r1",
                json!({"role": "function_result", "function_call_id": "c1", "function_id": "harness::ask",
                    "content": [{"type": "text", "text": "shown"}], "is_error": false}),
            ),
        ]
    }

    #[test]
    fn agent_call_is_unwrapped_and_paired_with_its_result() {
        let items = build_items(&ask_entries(), false);
        let Item::Call(call) = &items[1] else {
            panic!("expected a call, got {:?}", items[1]);
        };
        assert_eq!(
            (call.function_id.as_str(), call.status()),
            ("harness::ask", CallStatus::Ok)
        );
    }

    #[test]
    fn pending_ask_is_found_until_the_user_answers() {
        let mut entries = ask_entries();
        assert!(matches!(
            pending_ask(&build_items(&entries, false)),
            Some(AskLookup::Ready { .. })
        ));
        entries.push(entry(
            "u2",
            json!({"role": "user", "content": [{"type": "text", "text": "Stack: Rust"}]}),
        ));
        assert_eq!(pending_ask(&build_items(&entries, false)), None);
    }

    #[test]
    fn back_to_back_lookups_fold_into_one_group() {
        let read = |id: &str| json!({"type": "function_call", "id": id, "function_id": "coder::read-file", "arguments": {"path": "a"}});
        let entries = vec![entry(
            "a1",
            json!({"role": "assistant", "stop_reason": "end", "content": [read("c1"), read("c2"), read("c3")]}),
        )];
        let items = build_items(&entries, false);
        assert!(matches!(&items[..], [Item::Group { calls, .. }] if calls.len() == 3));
    }

    #[test]
    fn an_older_revision_never_overwrites_a_newer_one() {
        let mut transcript = Transcript::new("s");
        let mut newer = entry("a", json!({"role": "assistant", "content": []}));
        newer.revision = 3;
        let mut older = entry("a", json!({"role": "user", "content": []}));
        older.revision = 2;
        transcript.upsert(newer);
        transcript.upsert(older);
        assert_eq!(
            role(transcript.entries()[0].message.as_ref().unwrap()),
            "assistant"
        );
    }

    fn call_entry(id: &str, call_id: &str) -> Entry {
        entry(
            id,
            json!({"role": "assistant", "content": [
                {"type": "function_call", "id": call_id, "function_id": "shell::exec", "arguments": {}}
            ]}),
        )
    }

    #[test]
    fn a_call_the_conversation_moved_past_did_not_run() {
        let entries = vec![
            entry("u1", json!({"role": "user", "content": "one"})),
            call_entry("a1", "c1"),
            entry("u2", json!({"role": "user", "content": "two"})),
            call_entry("a2", "c2"),
        ];
        let statuses: Vec<CallStatus> = build_items(&entries, true)
            .iter()
            .filter_map(|item| match item {
                Item::Call(call) => Some(call.status()),
                _ => None,
            })
            .collect();
        assert_eq!(statuses, vec![CallStatus::Error, CallStatus::Running]);
    }

    fn call_statuses(entries: &[Entry], turn_active: bool) -> Vec<(CallStatus, String)> {
        build_items(entries, turn_active)
            .iter()
            .filter_map(|item| match item {
                Item::Call(call) => Some((
                    call.status(),
                    call.result
                        .as_ref()
                        .map(|r| r.text.clone())
                        .unwrap_or_default(),
                )),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_user_message_after_the_last_calls_means_they_did_not_run() {
        let entries = vec![
            entry("u1", json!({"role": "user", "content": "one"})),
            call_entry("a1", "c1"),
            entry("u2", json!({"role": "user", "content": "two"})),
        ];
        // The new turn runs, but `c1` belongs to the one before it.
        assert_eq!(
            call_statuses(&entries, true),
            vec![(CallStatus::Error, NOT_RUN.to_string())]
        );
    }

    #[test]
    fn an_unpaired_call_of_a_running_turn_is_running() {
        let entries = vec![
            entry("u1", json!({"role": "user", "content": "one"})),
            call_entry("a1", "c1"),
        ];
        assert_eq!(
            call_statuses(&entries, true),
            vec![(CallStatus::Running, String::new())]
        );
    }

    #[test]
    fn an_unpaired_call_of_an_ended_turn_did_not_run() {
        let entries = vec![
            entry("u1", json!({"role": "user", "content": "one"})),
            call_entry("a1", "c1"),
        ];
        assert_eq!(
            call_statuses(&entries, false),
            vec![(CallStatus::Error, NOT_RUN_ENDED.to_string())]
        );
    }

    #[test]
    fn a_failed_ask_is_not_pending() {
        let mut entries = ask_entries();
        entries[2] = entry(
            "r1",
            json!({"role": "function_result", "function_call_id": "c1",
                "content": [{"type": "text", "text": "bad input"}], "is_error": true}),
        );
        assert_eq!(pending_ask(&build_items(&entries, false)), None);
    }

    #[test]
    fn a_newest_page_keeps_a_revisioned_live_copy() {
        let mut transcript = Transcript::new("s");
        let mut live = entry("a", json!({"role": "assistant", "content": "live"}));
        live.revision = 2;
        transcript.upsert(live);
        transcript.load_page(
            TailPage {
                has_more: false,
                messages: vec![entry("a", json!({"role": "assistant", "content": "page"}))],
            },
            false,
        );
        let content = transcript.entries()[0]
            .message
            .as_ref()
            .and_then(|m| m.get("content"))
            .cloned();
        assert_eq!(content, Some(json!("live")));
    }

    #[test]
    fn hydration_fills_only_slots_that_are_still_elided() {
        let mut transcript = Transcript::new("s");
        let placeholder = |id: &str| {
            let mut e = entry(id, json!({"role": "assistant", "content": "elided"}));
            e.elided = true;
            e
        };
        transcript.load_page(
            TailPage {
                has_more: false,
                messages: vec![placeholder("a"), placeholder("b")],
            },
            false,
        );
        let mut live = entry("b", json!({"role": "assistant", "content": "live"}));
        live.revision = 1;
        transcript.upsert(live);
        transcript.replace_entries(vec![
            entry("a", json!({"role": "assistant", "content": "full"})),
            entry("b", json!({"role": "assistant", "content": "stale"})),
        ]);
        let contents: Vec<Value> = transcript
            .entries()
            .iter()
            .filter_map(|e| e.message.as_ref()?.get("content").cloned())
            .collect();
        assert_eq!(contents, vec![json!("full"), json!("live")]);
    }

    #[test]
    fn a_newest_page_keeps_live_entries_it_does_not_contain() {
        let mut transcript = Transcript::new("s");
        transcript.upsert(entry("live", json!({"role": "user", "content": []})));
        transcript.load_page(
            TailPage {
                has_more: false,
                messages: vec![entry("old", json!({"role": "user", "content": []}))],
            },
            false,
        );
        let ids: Vec<&str> = transcript
            .entries()
            .iter()
            .map(|e| e.entry_id.as_str())
            .collect();
        assert_eq!(ids, vec!["old", "live"]);
    }
}
