use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, bail, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const PAGE_SIZE: usize = 25;
/// Histories one discovery page may read, matches or not. A search that matches little would
/// otherwise parse every history on the host inside a single call; the page then ends early with
/// a cursor and the caller asks for the next one.
const SCAN_LIMIT: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    Codex,
    ClaudeCode,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::ClaudeCode => "claude-code",
        }
    }

    fn root(self) -> Result<PathBuf> {
        let variable = match self {
            Self::Codex => "CODEX_HOME",
            Self::ClaudeCode => "CLAUDE_CONFIG_DIR",
        };
        if let Some(path) = std::env::var_os(variable).filter(|p| !p.is_empty()) {
            return Ok(path.into());
        }
        let user_dir = std::env::var_os("HOME").context("User home directory is unavailable")?;
        Ok(PathBuf::from(user_dir).join(match self {
            Self::Codex => ".codex",
            Self::ClaudeCode => ".claude",
        }))
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ConversationSummary {
    pub id: String,
    pub source: Source,
    pub title: String,
    pub cwd: Option<String>,
    /// The folder a continued chat runs in. Claude Code: the folder the session was started
    /// in, which its history is filed under. Codex: the folder of the thread's latest settings,
    /// as `codex resume` picks it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_cwd: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// User and assistant turns that carry text: what the import calls messages.
    pub message_count: usize,
    /// Tool calls that came back with a recorded result.
    pub command_count: usize,
}

/// A tool the source's agent called during a turn, as the source recorded it.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ExternalCall {
    /// The source's own call identity; the matching result echoes it.
    pub id: String,
    /// The source's own tool name (`Bash`, `Read`, `exec`, `apply_patch`, `server::tool`).
    pub function_id: String,
    /// The recorded arguments, verbatim.
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ExternalMessage {
    pub id: String,
    /// `user`, `assistant`, or `function_result`.
    pub role: String,
    pub text: String,
    pub timestamp: i64,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub native_stop_reason: Option<String>,
    /// The calls an assistant turn made, in order; empty for every other role.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<ExternalCall>,
    /// On a `function_result`: the call it answers and the tool that ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_id: Option<String>,
    /// On a `function_result`: whether the source recorded the call as failed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_error: bool,
}

impl ExternalMessage {
    pub(super) fn new(id: impl Into<String>, role: &str, text: String, timestamp: i64) -> Self {
        Self {
            id: id.into(),
            role: role.into(),
            text,
            timestamp,
            model: None,
            provider: None,
            native_stop_reason: None,
            calls: Vec::new(),
            call_id: None,
            function_id: None,
            is_error: false,
        }
    }

    fn is_turn(&self) -> bool {
        self.role != "function_result"
    }
}

pub struct Transcript {
    pub conversation: ConversationSummary,
    pub messages: Vec<ExternalMessage>,
    pub warnings: Vec<String>,
    /// Claude Code only: the folders its rows name, each once, in order.
    pub(super) folders: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct SkippedHistory {
    pub id: String,
    pub reason: String,
}

#[derive(Serialize, JsonSchema)]
pub struct Catalog {
    pub source: Source,
    pub directory: String,
    pub available: bool,
    pub conversations: Vec<ConversationSummary>,
    pub next_cursor: Option<String>,
    /// Histories on this page that were empty, unsupported, or unreadable.
    pub skipped: usize,
    /// Those histories, each with why it is not listed.
    pub skipped_histories: Vec<SkippedHistory>,
    /// Real problems with the listing; empty on a clean read.
    pub warnings: Vec<String>,
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn timestamp(value: &Value) -> Result<i64> {
    let value = value.as_str().context("Message timestamp is missing")?;
    Ok(chrono::DateTime::parse_from_rfc3339(value)
        .context("Invalid message timestamp")?
        .timestamp_millis())
}

fn content_text(content: &Value, block_type: &str) -> String {
    if let Some(value) = content.as_str() {
        return value.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| text(block, "type") == Some(block_type))
        .filter_map(|block| text(block, "text"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Claude Code files bash-mode and slash-command activity (what the person ran, and what it
/// printed) as user rows that open with one of these tags. Only `<command-name>` and
/// `<command-args>` are the person's words: the command they ran and what they typed after it.
const CLAUDE_COMMAND_TAGS: [&str; 9] = [
    "bash-input",
    "bash-stdout",
    "bash-stderr",
    "command-name",
    "command-message",
    "command-args",
    "local-command-stdout",
    "local-command-stderr",
    "local-command-caveat",
];

fn claude_command_tag(body: &str) -> Option<&str> {
    body.trim_start()
        .strip_prefix('<')
        .and_then(|rest| rest.split_once('>'))
        .map(|(tag, _)| tag)
        // Closed, too: typed text may open with the bare tag.
        .filter(|tag| CLAUDE_COMMAND_TAGS.contains(tag) && body.contains(&format!("</{tag}>")))
}

/// The text of the first `<tag>…</tag>` in `body`, or "" when it has none.
fn tag_value<'a>(body: &'a str, tag: &str) -> &'a str {
    body.split_once(&format!("<{tag}>"))
        .and_then(|(_, rest)| rest.split_once(&format!("</{tag}>")))
        .map_or("", |(value, _)| value)
}

/// A Codex tool item as one call: the source's tool name and the arguments it ran with.
/// `None` for item kinds this import does not carry (image views, sub-agent chatter).
fn codex_call(kind: &str, entry_id: &str, item: &Value) -> Option<ExternalCall> {
    let (function_id, arguments) = match kind {
        "CommandExecution" => {
            let argv: Vec<&str> = item["command"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            // Codex runs shell as `bash -lc <script>`: keep the script, not the wrapper.
            let command = match argv.as_slice() {
                [_, flag, script] if matches!(*flag, "-lc" | "-c") => (*script).to_owned(),
                _ => argv.join(" "),
            };
            let cwd = text(item, "cwd").map(|cwd| cwd.strip_prefix("file://").unwrap_or(cwd));
            ("exec".to_owned(), json!({"command": command, "cwd": cwd}))
        }
        "FileChange" => (
            "apply_patch".to_owned(),
            json!({"changes": item["changes"]}),
        ),
        "McpToolCall" => (
            format!(
                "{}::{}",
                text(item, "server").unwrap_or("mcp"),
                text(item, "tool").unwrap_or("tool")
            ),
            item["arguments"].clone(),
        ),
        "WebSearch" => ("web_search".to_owned(), json!({"query": item["query"]})),
        _ => return None,
    };
    Some(ExternalCall {
        id: entry_id.to_owned(),
        function_id,
        arguments,
    })
}

/// What a Codex tool item recorded coming back, and whether the source counted it as a failure.
fn codex_result(kind: &str, item: &Value) -> (String, bool) {
    let failed = text(item, "status").is_some_and(|status| status != "completed");
    let streams = || {
        [text(item, "stdout"), text(item, "stderr")]
            .into_iter()
            .flatten()
            .filter(|stream| !stream.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    match kind {
        "CommandExecution" => (
            text(item, "aggregated_output")
                .map(str::to_owned)
                .unwrap_or_else(streams),
            failed || item["exit_code"].as_i64().is_some_and(|code| code != 0),
        ),
        "FileChange" => (streams(), failed),
        "McpToolCall" => {
            let result = &item["result"];
            (
                content_text(&result["content"], "text"),
                failed || result["isError"] == true,
            )
        }
        _ => (String::new(), failed),
    }
}

/// One call as the assistant turn that made it, plus the `function_result` that answers it.
fn call_pair(
    call: ExternalCall,
    output: String,
    is_error: bool,
    (started_at, completed_at): (i64, i64),
    (model, provider): (&Option<String>, &Option<String>),
) -> [ExternalMessage; 2] {
    let mut turn = ExternalMessage::new(
        format!("{}:call", call.id),
        "assistant",
        String::new(),
        started_at,
    );
    turn.model = model.clone();
    turn.provider = provider.clone();
    let mut result = ExternalMessage::new(
        format!("{}:result", call.id),
        "function_result",
        output,
        completed_at,
    );
    result.call_id = Some(call.id.clone());
    result.function_id = Some(call.function_id.clone());
    result.is_error = is_error;
    turn.calls.push(call);
    [turn, result]
}

/// What a Claude Code row follows.
enum Link {
    Start,
    Parent(String),
    /// A compaction, and the row that was the last before it.
    Compacted(String),
}

/// What of a history file is not in the rows it gave.
#[derive(Default)]
struct Unread {
    /// Its last line is still being written.
    unfinished: bool,
    /// Lines that are no row: a write that was cut. The agents read past them too.
    broken: usize,
    /// A message follows one that is not in the file.
    gap: bool,
}

fn records(mut reader: impl BufRead, mut visit: impl FnMut(Value) -> Result<()>) -> Result<Unread> {
    let mut line = Vec::new();
    let mut unread = Unread::default();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(unread);
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice(&line) {
            Ok(row) => visit(row)?,
            Err(_) if line.ends_with(b"\n") => unread.broken += 1,
            Err(_) => {
                unread.unfinished = true;
                return Ok(unread);
            }
        }
    }
}

fn parse(source: Source, id: &str, reader: impl BufRead, modified_at: i64) -> Result<Transcript> {
    let mut messages = Vec::new();
    let mut cwd = None;
    let mut launch_cwd = None;
    let mut folders = Vec::new();
    let mut title = None;
    let unread = match source {
        Source::Codex => {
            let mut has_meta = false;
            let mut settings_cwd = None;
            let mut provider = None;
            let mut model = None;
            let mut seen = HashSet::new();
            // `update_plan` is not a completed item: the source records a call row, then its
            // output row. Hold the call until the output arrives so the pair lands together.
            let mut plan_calls: HashMap<String, (ExternalCall, i64)> = HashMap::new();
            let unread = records(reader, |row| {
                let payload = &row["payload"];
                match text(&row, "type") {
                    Some("session_meta") => {
                        ensure!(
                            text(payload, "id") == Some(id),
                            "Session identity does not match its history file"
                        );
                        ensure!(
                            payload.get("agent_path").is_none(),
                            "Subagent histories are not supported in this import"
                        );
                        cwd = text(payload, "cwd").map(str::to_owned);
                        provider = text(payload, "model_provider").map(str::to_owned);
                        has_meta = true;
                    }
                    Some("turn_context") => model = text(payload, "model").map(str::to_owned),
                    Some("response_item") => match text(payload, "type") {
                        Some("function_call") if text(payload, "name") == Some("update_plan") => {
                            let (Some(call_id), Ok(started_at)) =
                                (text(payload, "call_id"), timestamp(&row["timestamp"]))
                            else {
                                return Ok(());
                            };
                            let arguments = text(payload, "arguments").map_or(Value::Null, |raw| {
                                serde_json::from_str(raw).unwrap_or_else(|_| raw.into())
                            });
                            let call = ExternalCall {
                                id: call_id.to_owned(),
                                function_id: "update_plan".into(),
                                arguments,
                            };
                            plan_calls.insert(call_id.to_owned(), (call, started_at));
                        }
                        Some("function_call_output") => {
                            let Some((call, started_at)) =
                                text(payload, "call_id").and_then(|id| plan_calls.remove(id))
                            else {
                                return Ok(());
                            };
                            if !seen.insert(format!("{}:call", call.id)) {
                                return Ok(());
                            }
                            let completed_at = timestamp(&row["timestamp"]).unwrap_or(started_at);
                            let output = match &payload["output"] {
                                Value::String(output) => output.clone(),
                                Value::Null => String::new(),
                                other => other.to_string(),
                            };
                            messages.extend(call_pair(
                                call,
                                output,
                                false,
                                (started_at, completed_at),
                                (&model, &provider),
                            ));
                        }
                        _ => {}
                    },
                    Some("event_msg") => {
                        ensure!(
                            text(payload, "type") != Some("thread_rolled_back"),
                            "Rewound Codex histories are not supported in this import"
                        );
                        if text(payload, "type") == Some("thread_settings_applied")
                            && text(payload, "thread_id") == Some(id)
                            && let Some(folder) = text(&payload["thread_settings"], "cwd")
                        {
                            settings_cwd = Some(folder.to_owned());
                        }
                        if text(payload, "type") != Some("item_completed") {
                            return Ok(());
                        }
                        let item = &payload["item"];
                        let Some(kind) = text(item, "type") else {
                            return Ok(());
                        };
                        let entry_id = text(item, "id").context("Codex item ID is missing")?;
                        let completed_at = payload["completed_at_ms"]
                            .as_i64()
                            .context("Codex item completion time is missing")?;
                        let (role, body) = match kind {
                            "UserMessage" => ("user", content_text(&item["content"], "text")),
                            "AgentMessage" => ("assistant", content_text(&item["content"], "Text")),
                            // A plan-mode proposal: the only place its text is recorded.
                            "Plan" => (
                                "assistant",
                                text(item, "text").unwrap_or_default().to_owned(),
                            ),
                            _ => {
                                // Tool activity arrives already resolved: one call, then the
                                // result the source recorded for it.
                                let Some(call) = codex_call(kind, entry_id, item) else {
                                    return Ok(());
                                };
                                ensure!(
                                    seen.insert(entry_id.to_owned()),
                                    "The history repeats a completed item ID"
                                );
                                let (output, is_error) = codex_result(kind, item);
                                let started_at =
                                    payload["started_at_ms"].as_i64().unwrap_or(completed_at);
                                messages.extend(call_pair(
                                    call,
                                    output,
                                    is_error,
                                    (started_at, completed_at),
                                    (&model, &provider),
                                ));
                                return Ok(());
                            }
                        };
                        if body.trim().is_empty() {
                            return Ok(());
                        }
                        if kind == "Plan" {
                            // A turn's plan completes again each time it is revised, under the
                            // same ID: the latest revision is the plan.
                            messages.retain(|message| message.id != entry_id);
                        } else {
                            ensure!(
                                seen.insert(entry_id.to_owned()),
                                "The history repeats a completed message ID"
                            );
                        }
                        let mut message = ExternalMessage::new(entry_id, role, body, completed_at);
                        message.model = model.clone();
                        message.provider = provider.clone();
                        messages.push(message);
                    }
                    _ => {}
                }
                Ok(())
            })?;
            ensure!(has_meta, "Codex session metadata is missing");
            launch_cwd = settings_cwd.or_else(|| cwd.clone());
            ensure!(
                messages.iter().any(ExternalMessage::is_turn),
                "No supported Codex messages found; completed item events are required"
            );
            unread
        }
        Source::ClaudeCode => {
            // Keep the parent graph with each row's text and tool activity; never reasoning.
            let mut nodes = HashMap::new();
            // The rows' ids in the file's order, and where each is.
            let mut order: Vec<String> = Vec::new();
            let mut places: HashMap<String, usize> = HashMap::new();
            // Where the first row that follows each id is.
            let mut followed: HashMap<String, usize> = HashMap::new();
            let mut leaf = None;
            let mut custom_title = None;
            let mut unread = records(reader, |row| {
                if row["isSidechain"] == true {
                    return Ok(());
                }
                if let Some(value) = text(&row, "cwd") {
                    if !folders.iter().any(|folder| folder == value) {
                        folders.push(value.to_owned());
                    }
                    cwd = Some(value.to_owned());
                }
                match text(&row, "type") {
                    Some("custom-title") => {
                        custom_title = text(&row, "customTitle").map(str::to_owned)
                    }
                    Some("ai-title") => title = text(&row, "aiTitle").map(str::to_owned),
                    _ => {}
                }
                // One seen before is an old line written again.
                if let Some(entry_id) = text(&row, "uuid").filter(|id| !places.contains_key(*id)) {
                    let role = text(&row, "type").filter(|r| matches!(*r, "user" | "assistant"));
                    if role.is_some() {
                        leaf = Some(entry_id.to_owned());
                    }
                    let projected = (|| -> Result<Vec<ExternalMessage>> {
                        let Some(role) = role else {
                            return Ok(Vec::new());
                        };
                        if row["isMeta"] == true || row["isCompactSummary"] == true {
                            return Ok(Vec::new());
                        }
                        let message = &row["message"];
                        let content = &message["content"];
                        let when = timestamp(&row["timestamp"])?;
                        let body = content_text(content, "text");
                        let blocks = content.as_array().into_iter().flatten();
                        let mut out = Vec::new();
                        if role == "assistant" {
                            let calls: Vec<_> = blocks
                                .filter(|block| text(block, "type") == Some("tool_use"))
                                .map(|block| ExternalCall {
                                    id: text(block, "id").unwrap_or_default().to_owned(),
                                    function_id: text(block, "name").unwrap_or("tool").to_owned(),
                                    arguments: block.get("input").cloned().unwrap_or(Value::Null),
                                })
                                .collect();
                            if body.trim().is_empty() && calls.is_empty() {
                                return Ok(out);
                            }
                            let mut turn = ExternalMessage::new(entry_id, role, body, when);
                            turn.model = text(message, "model").map(str::to_owned);
                            turn.provider = Some("anthropic".into());
                            turn.native_stop_reason =
                                text(message, "stop_reason").map(str::to_owned);
                            turn.calls = calls;
                            out.push(turn);
                            return Ok(out);
                        }
                        // A user row is the person's text, or the results of the calls before
                        // it: the source files those under the user role, this import does not.
                        for (index, block) in blocks.enumerate() {
                            if text(block, "type") != Some("tool_result") {
                                continue;
                            }
                            let mut result = ExternalMessage::new(
                                format!("{entry_id}:{index}"),
                                "function_result",
                                content_text(&block["content"], "text"),
                                when,
                            );
                            result.call_id = text(block, "tool_use_id").map(str::to_owned);
                            result.is_error = block["is_error"] == true;
                            out.push(result);
                        }
                        let body = match claude_command_tag(&body) {
                            None => body,
                            // The tags come in either order, so look each one up.
                            Some("command-name" | "command-message" | "command-args") => format!(
                                "{} {}",
                                tag_value(&body, "command-name"),
                                tag_value(&body, "command-args")
                            )
                            .trim()
                            .to_owned(),
                            Some(_) => String::new(),
                        };
                        if !body.trim().is_empty() {
                            out.push(ExternalMessage::new(entry_id, role, body, when));
                        }
                        Ok(out)
                    })();
                    let place = order.len();
                    places.insert(entry_id.to_owned(), place);
                    order.push(entry_id.to_owned());
                    let link = match text(&row, "parentUuid") {
                        Some(parent) => {
                            followed.entry(parent.to_owned()).or_insert(place);
                            Link::Parent(parent.to_owned())
                        }
                        // A compaction starts over with no parent, and names the row it came after.
                        None => match text(&row, "logicalParentUuid") {
                            Some(after) => Link::Compacted(after.to_owned()),
                            None => Link::Start,
                        },
                    };
                    nodes.insert(entry_id.to_owned(), (link, projected));
                }
                Ok(())
            })?;
            title = custom_title.or(title);
            let mut visited = HashSet::new();
            while let Some(entry_id) = leaf {
                ensure!(
                    visited.insert(entry_id.clone()),
                    "The history contains a parent cycle"
                );
                let (link, projected) = nodes
                    .remove(&entry_id)
                    .context("The history has a missing parent message")?;
                let place = places[&entry_id];
                let row_before = |place: usize| Some(order[place.checked_sub(1)?].clone());
                // The walk is leaf-first; reversing each row's own messages here keeps
                // them in order once the whole list is reversed below.
                messages.extend(projected?.into_iter().rev());
                leaf = match link {
                    Link::Start => None,
                    // It was cut, or never written: Claude Code goes on after it, and so does
                    // its worker's reading of the file.
                    Link::Parent(parent) if !places.contains_key(&parent) => {
                        unread.gap = true;
                        // Where it was: before all that follow it, on every branch.
                        row_before(followed[&parent])
                    }
                    Link::Parent(parent) => Some(parent),
                    // The copy of a compacted session can name a row it has further on, or none.
                    Link::Compacted(after) => match places.get(&after) {
                        Some(found) if *found < place => Some(after),
                        _ => row_before(place),
                    },
                };
            }
            messages.reverse();
            // A parallel batch is filed one assistant row per call, so a call's result can sit
            // on a sibling branch the walk above never visited. The rows still in `nodes` are
            // exactly those: put each result right after the call it answers.
            let mut sibling_results: HashMap<String, ExternalMessage> = nodes
                .into_values()
                .filter_map(|(_, projected)| projected.ok())
                .flatten()
                .filter(|message| message.role == "function_result")
                .filter_map(|message| Some((message.call_id.clone()?, message)))
                .collect();
            if !sibling_results.is_empty() {
                let answered: HashSet<&str> = messages
                    .iter()
                    .filter_map(|message| message.call_id.as_deref())
                    .collect();
                sibling_results.retain(|id, _| !answered.contains(id.as_str()));
                let mut ordered = Vec::with_capacity(messages.len() + sibling_results.len());
                for message in messages {
                    let recovered: Vec<_> = message
                        .calls
                        .iter()
                        .filter_map(|call| sibling_results.remove(&call.id))
                        .collect();
                    ordered.push(message);
                    ordered.extend(recovered);
                }
                messages = ordered;
            }
            // Results are met before the calls they answer: name them now that every
            // call on the branch is known.
            let names: HashMap<String, String> = messages
                .iter()
                .flat_map(|message| message.calls.iter())
                .map(|call| (call.id.clone(), call.function_id.clone()))
                .collect();
            for message in &mut messages {
                if message.role == "function_result" {
                    message.function_id = Some(
                        message
                            .call_id
                            .as_deref()
                            .and_then(|id| names.get(id).cloned())
                            .unwrap_or_else(|| "tool".into()),
                    );
                }
            }
            ensure!(
                messages.iter().any(ExternalMessage::is_turn),
                "No supported Claude Code messages found"
            );
            unread
        }
    };
    // What the import leaves behind (reasoning, attachments, subagents) is the
    // same for every history, so the dialog says it once; warnings are for
    // problems with this one.
    let mut warnings = Vec::new();
    if unread.unfinished {
        warnings.push("The last record is still being written and was omitted. Wait for the source to finish before importing its complete history.".into());
    }
    if unread.broken > 0 {
        warnings.push(match unread.broken {
            1 => "1 line of this history could not be read and was left out.".into(),
            n => format!("{n} lines of this history could not be read and were left out."),
        });
    }
    if unread.gap {
        warnings
            .push("This history has a gap: a message follows one that is not in its file.".into());
    }
    let first = messages.first().context("The history has no messages")?;
    let last = messages.last().context("The history has no messages")?;
    let title = title
        .or_else(|| {
            messages
                .iter()
                .filter(|m| m.role == "user")
                .find_map(|m| title_from_prompt(&m.text))
        })
        .unwrap_or_else(|| fallback_title(cwd.as_deref(), first.timestamp));
    let message_count = messages
        .iter()
        .filter(|m| m.is_turn() && !m.text.trim().is_empty())
        .count();
    let command_count = messages.iter().filter(|m| !m.is_turn()).count();
    Ok(Transcript {
        conversation: ConversationSummary {
            id: id.into(),
            source,
            title,
            cwd,
            launch_cwd,
            created_at: first.timestamp,
            updated_at: modified_at.max(last.timestamp),
            message_count,
            command_count,
        },
        messages,
        warnings,
        folders,
    })
}

/// Blocks that hosts and agents wrap around the person's words: Conductor's
/// `<system_instruction>`, Codex's `<environment_context>` and AGENTS.md
/// `<user_instructions>`, Claude Code's reminders and slash-command echoes.
/// Matched without regard to case; a leading block of any other tag goes too.
const INJECTED_TAGS: &[&str] = &[
    "system_instruction",
    "system-instruction",
    "system-reminder",
    "system_reminder",
    "environment_context",
    "user_instructions",
    "developer_instructions",
    "instructions",
    "command-name",
    "command-message",
    "command-args",
    "command-contents",
    "local-command-stdout",
    "local-command-stderr",
    "local-command-caveat",
    "user-prompt-submit-hook",
    "ide_selection",
    "ide_opened_file",
    "ide_diagnostics",
    "turn_aborted",
    "user_shell_command",
    "bash-input",
    "bash-stdout",
    "bash-stderr",
    "task-notification",
];

/// Lines an agent adds outside any tag: Claude Code's local-command caveat,
/// Codex's AGENTS.md heading, interruption markers, attachment notices.
const INJECTED_LINES: &[&str] = &[
    "caveat: the messages below were generated by the user",
    "# agents.md instructions for",
    "[request interrupted by user",
    "the user has attached these files",
];

/// `<name ...>` at the start of `tail`: the lower-cased name and the opening tag's length.
fn open_tag(tail: &str) -> Option<(String, usize)> {
    let body = tail.strip_prefix('<')?;
    let name_len = body
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':')))
        .unwrap_or(body.len());
    let name = &body[..name_len];
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let after = &body[name_len..];
    if !(after.starts_with('>') || after.starts_with(char::is_whitespace)) {
        return None;
    }
    let end = after.find('>')?;
    if after[..end].contains('\n') {
        return None;
    }
    Some((name.to_ascii_lowercase(), 1 + name_len + end + 1))
}

/// The person's own words in a recorded prompt: injected wrapper blocks,
/// agent boilerplate lines and attachment paths removed. Empty when the turn
/// was all context.
pub(super) fn prompt_text(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    let mut leading = true;
    while let Some(start) = rest.find('<') {
        let (before, tail) = rest.split_at(start);
        kept.push_str(before);
        if !before.trim().is_empty() {
            leading = false;
        }
        if let Some((name, open_len)) = open_tag(tail) {
            let injected = INJECTED_TAGS.contains(&name.as_str());
            if leading || injected {
                let close = format!("</{name}>");
                let inner = &tail[open_len..];
                match inner.to_ascii_lowercase().find(&close) {
                    Some(at) => {
                        rest = &inner[at + close.len()..];
                        continue;
                    }
                    // A known wrapper cut short (a clipped record) runs to the end.
                    None if injected => {
                        rest = "";
                        break;
                    }
                    None => {}
                }
            }
        }
        kept.push('<');
        rest = &tail[1..];
        leading = false;
    }
    kept.push_str(rest);
    kept.lines()
        .filter(|line| {
            let lower = line.trim().to_lowercase();
            !INJECTED_LINES
                .iter()
                .any(|prefix| lower.starts_with(prefix))
        })
        .map(|line| {
            line.split(' ')
                .filter(|word| !word.contains(".context/attachments/"))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

/// A one-line title from a prompt: its first line of the person's own words,
/// cut at the first sentence when that is long enough to name the work, and
/// at a word inside 100 characters otherwise.
pub(super) fn title_from_prompt(text: &str) -> Option<String> {
    let cleaned = prompt_text(text);
    let line = cleaned
        .lines()
        .map(|line| line.trim_start_matches(['#', '>', '-', '*', ' ']).trim())
        .find(|line| !line.is_empty())?;
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut title = line.as_str();
    for (at, mark) in line.match_indices(['.', '?', '!']) {
        let next = line[at + 1..].chars().next();
        if at >= 12 && next.is_none_or(char::is_whitespace) {
            title = if mark == "." {
                &line[..at]
            } else {
                &line[..at + 1]
            };
            break;
        }
    }
    const LIMIT: usize = 100;
    if title.chars().count() <= LIMIT {
        return Some(title.to_owned());
    }
    let clipped: String = title.chars().take(LIMIT).collect();
    let cut = clipped
        .rfind(' ')
        .filter(|&at| at > LIMIT / 2)
        .unwrap_or(clipped.len());
    Some(format!(
        "{}…",
        clipped[..cut].trim_end_matches([',', ';', ':', ' '])
    ))
}

/// `workers · Oct 25` for a history with no words of its own to title it by.
fn fallback_title(cwd: Option<&str>, started_at: i64) -> String {
    let project = cwd
        .and_then(|cwd| cwd.split(['/', '\\']).rfind(|s| !s.is_empty()))
        .unwrap_or("Conversation");
    match chrono::DateTime::from_timestamp_millis(started_at) {
        Some(when) => format!("{project} · {}", when.format("%b %-d")),
        None => project.to_owned(),
    }
}

fn collect_files(path: &Path, depth: usize, files: &mut Vec<PathBuf>) -> Result<()> {
    if !path.exists() || path.symlink_metadata()?.file_type().is_symlink() {
        return Ok(());
    }
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() && depth > 0 {
            collect_files(&entry.path(), depth - 1, files)?;
        } else if kind.is_file() && entry.path().extension().is_some_and(|ext| ext == "jsonl") {
            files.push(entry.path());
        }
    }
    Ok(())
}

fn files(source: Source, root: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    match source {
        Source::Codex => {
            collect_files(&root.join("sessions"), 3, &mut paths)?;
            collect_files(&root.join("archived_sessions"), 0, &mut paths)?;
        }
        Source::ClaudeCode => collect_files(&root.join("projects"), 1, &mut paths)?,
    }
    paths.sort_by_cached_key(|path| {
        std::cmp::Reverse(fs::metadata(path).and_then(|m| m.modified()).ok())
    });
    Ok(paths)
}

fn file_id(source: Source, path: &Path) -> Option<&str> {
    let stem = path.file_stem()?.to_str()?;
    let id = match source {
        Source::Codex => stem.get(stem.len().checked_sub(36)?..)?,
        Source::ClaudeCode => stem,
    };
    uuid::Uuid::parse_str(id).ok().map(|_| id)
}

fn read_file(source: Source, root: &Path, path: &Path) -> Result<Transcript> {
    ensure!(
        !path.symlink_metadata()?.file_type().is_symlink(),
        "History symlinks are not supported"
    );
    let canonical = path.canonicalize()?;
    ensure!(
        canonical.starts_with(root.canonicalize()?),
        "History is outside the source directory"
    );
    let id = file_id(source, path).context("Invalid history filename")?;
    let file = fs::File::open(canonical)?;
    let metadata = file.metadata()?;
    let modified_at = metadata.modified()?.duration_since(UNIX_EPOCH)?.as_millis() as i64;
    // Snapshot the observed length so a live source cannot extend this read indefinitely.
    let mut transcript = parse(
        source,
        id,
        BufReader::new(file.take(metadata.len())),
        modified_at,
    )?;
    if source == Source::ClaudeCode {
        let project = path.parent().and_then(Path::file_name);
        transcript.conversation.launch_cwd = transcript
            .folders
            .iter()
            .find(|folder| {
                claude_project_dir(folder)
                    .as_deref()
                    .map(std::ffi::OsStr::new)
                    == project
            })
            .cloned();
    }
    Ok(transcript)
}

/// The name Claude Code files a folder's histories under: every UTF-16 unit
/// that is not an ASCII letter or digit becomes '-'. `None` past 200 units,
/// where Claude Code cuts the name and appends a hash this does not compute.
fn claude_project_dir(cwd: &str) -> Option<String> {
    let units: Vec<u16> = cwd.encode_utf16().collect();
    (units.len() <= 200).then(|| {
        units
            .iter()
            .map(|&unit| match char::from_u32(unit.into()) {
                Some(c) if c.is_ascii_alphanumeric() => c,
                _ => '-',
            })
            .collect()
    })
}

pub fn discover(source: Source, query: Option<&str>, cursor: Option<&str>) -> Result<Catalog> {
    discover_at(source, &source.root()?, query, cursor)
}

fn discover_at(
    source: Source,
    root: &Path,
    query: Option<&str>,
    cursor: Option<&str>,
) -> Result<Catalog> {
    let mut catalog = Catalog {
        source,
        directory: root.display().to_string(),
        available: root.is_dir(),
        conversations: Vec::new(),
        next_cursor: None,
        skipped: 0,
        skipped_histories: Vec::new(),
        warnings: Vec::new(),
    };
    if !catalog.available {
        return Ok(catalog);
    }
    let paths = files(source, root)?;
    let offset = cursor
        .map(str::parse::<usize>)
        .transpose()
        .context("Invalid history cursor")?
        .unwrap_or(0);
    ensure!(
        offset <= paths.len(),
        "History cursor expired; refresh the list"
    );
    let query = query.unwrap_or("").trim().to_lowercase();
    let mut seen = HashSet::new();
    for (scanned, (index, path)) in paths.iter().enumerate().skip(offset).enumerate() {
        if scanned == SCAN_LIMIT {
            catalog.next_cursor = Some(index.to_string());
            break;
        }
        let Some(id) = file_id(source, path) else {
            continue;
        };
        let transcript = match read_file(source, root, path) {
            Ok(transcript) => transcript,
            Err(error) => {
                catalog.skipped += 1;
                catalog.skipped_histories.push(SkippedHistory {
                    id: id.into(),
                    reason: format!("{error:#}"),
                });
                continue;
            }
        };
        let c = transcript.conversation;
        if !seen.insert(c.id.clone()) {
            continue;
        }
        // Fewer characters of an id would find any history.
        let by_id = query.len() >= 8 && c.id.starts_with(&query);
        if !query.is_empty()
            && !by_id
            && !c.title.to_lowercase().contains(&query)
            && !c
                .cwd
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .contains(&query)
        {
            continue;
        }
        catalog.conversations.push(c);
        if catalog.conversations.len() == PAGE_SIZE {
            catalog.next_cursor = (index + 1 < paths.len()).then(|| (index + 1).to_string());
            break;
        }
    }
    Ok(catalog)
}

pub fn read(source: Source, id: &str) -> Result<Transcript> {
    read_at(source, &source.root()?, id)
}

fn read_at(source: Source, root: &Path, id: &str) -> Result<Transcript> {
    ensure!(
        uuid::Uuid::parse_str(id).is_ok(),
        "Invalid external conversation ID"
    );
    let matches: Vec<_> = files(source, root)?
        .into_iter()
        .filter(|path| file_id(source, path) == Some(id))
        .collect();
    match matches.as_slice() {
        [path] => read_file(source, root, path),
        [] => bail!("The source history is no longer available"),
        _ => {
            bail!("Multiple history files have this identity; resolve the duplicate at the source")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "0198ff66-9317-7000-8000-000000000001";
    fn jsonl(rows: Vec<Value>) -> Vec<u8> {
        rows.into_iter()
            .map(|r| format!("{r}\n"))
            .collect::<String>()
            .into_bytes()
    }
    fn claude(id: &str, parent: Option<&str>, role: &str, body: Value) -> Value {
        json!({"type":role,"uuid":id,"parentUuid":parent,"timestamp":"2026-09-15T12:00:00Z", "message":{"role":role,"content":body,"model":"example"}})
    }

    #[test]
    fn codex_uses_completed_items_once_and_keeps_original_timestamps() {
        let bytes = jsonl(vec![
            json!({"type":"session_meta","payload":{"id":ID,"cwd":"/project","model_provider":"openai"}}),
            json!({"type":"turn_context","payload":{"model":"example"}}),
            json!({"type":"response_item","payload":{"role":"user","content":[{"type":"text","text":"internal instructions"}]}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":1000,"item":{"type":"UserMessage","id":"u1","content":[{"type":"text","text":"hello"},{"type":"image","image_url":"private"}]}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","started_at_ms":1500,"completed_at_ms":1800,"item":{"type":"CommandExecution","id":"exec-1","command":["/bin/bash","-lc","cargo test"],"cwd":"file:///project","status":"completed","exit_code":1,"aggregated_output":"1 failed","stdout":"","stderr":""}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":1900,"item":{"type":"Plan","id":"plan-1"}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":2000,"item":{"type":"AgentMessage","id":"a1","content":[{"type":"Text","text":"hello back"}]}}}),
        ]);
        let result = parse(Source::Codex, ID, bytes.as_slice(), 3000).unwrap();
        let roles: Vec<_> = result.messages.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(roles, ["user", "assistant", "function_result", "assistant"]);
        assert_eq!(result.messages[0].text, "hello");
        assert_eq!(result.messages[0].timestamp, 1000);
        let call = &result.messages[1].calls[0];
        assert_eq!(call.id, "exec-1");
        assert_eq!(call.function_id, "exec");
        assert_eq!(
            call.arguments,
            json!({"command":"cargo test","cwd":"/project"})
        );
        assert_eq!(result.messages[1].timestamp, 1500);
        let outcome = &result.messages[2];
        assert_eq!(outcome.call_id.as_deref(), Some("exec-1"));
        assert_eq!(outcome.function_id.as_deref(), Some("exec"));
        assert_eq!(outcome.text, "1 failed");
        assert!(outcome.is_error);
        assert_eq!(outcome.timestamp, 1800);
        assert_eq!(result.messages[3].model.as_deref(), Some("example"));
        assert_eq!(result.conversation.title, "hello");
        assert_eq!(result.conversation.cwd.as_deref(), Some("/project"));
    }

    #[test]
    fn claude_follows_latest_branch_and_carries_tool_calls_as_function_rows() {
        let mut internal = claude("meta", Some("root"), "user", json!("system context"));
        internal["isMeta"] = json!(true);
        let mut sidechain = claude("child", None, "assistant", json!("child text"));
        sidechain["isSidechain"] = json!(true);
        let bytes = jsonl(vec![
            claude("root", None, "user", json!("repeat")),
            claude("abandoned", Some("root"), "assistant", json!("old branch")),
            internal,
            claude(
                "call",
                Some("meta"),
                "assistant",
                json!([{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"ls"}}]),
            ),
            claude(
                "tool",
                Some("call"),
                "user",
                json!([{"type":"tool_result","tool_use_id":"toolu_1","content":"tool output","is_error":true}]),
            ),
            claude(
                "answer",
                Some("tool"),
                "assistant",
                json!([{"type":"thinking","thinking":"private"},{"type":"text","text":"answer"}]),
            ),
            claude("repeat", Some("answer"), "user", json!("repeat")),
            sidechain,
        ]);
        let result = parse(Source::ClaudeCode, ID, bytes.as_slice(), 0).unwrap();
        assert_eq!(
            result
                .messages
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["root", "call", "tool:0", "answer", "repeat"]
        );
        let turn = &result.messages[1];
        assert_eq!(turn.role, "assistant");
        assert_eq!(turn.text, "");
        assert_eq!(turn.calls[0].id, "toolu_1");
        assert_eq!(turn.calls[0].function_id, "Bash");
        assert_eq!(turn.calls[0].arguments, json!({"command":"ls"}));
        let outcome = &result.messages[2];
        assert_eq!(outcome.role, "function_result");
        assert_eq!(outcome.call_id.as_deref(), Some("toolu_1"));
        assert_eq!(outcome.function_id.as_deref(), Some("Bash"));
        assert_eq!(outcome.text, "tool output");
        assert!(outcome.is_error);
        assert_eq!(result.messages[0].text, result.messages[4].text);
        assert_eq!(result.messages[0].timestamp, 1789473600000);
        assert_eq!(result.conversation.title, "repeat");
    }

    #[test]
    fn claude_keeps_typed_commands_but_skips_bash_mode_and_command_output() {
        let mut expansion = claude(
            "expansion",
            Some("skill"),
            "user",
            json!("Review the pull request.\n\nARGUMENTS: PR 1234"),
        );
        expansion["isMeta"] = json!(true);
        let bytes = jsonl(vec![
            claude(
                "skill",
                None,
                "user",
                json!(
                    "<command-message>review</command-message>\n<command-name>/review</command-name>\n<command-args>PR 1234</command-args>"
                ),
            ),
            expansion,
            claude("reply", Some("expansion"), "assistant", json!("reviewed")),
            claude(
                "command",
                Some("reply"),
                "user",
                json!(
                    "<command-name>/model</command-name>\n<command-message>model</command-message>\n<command-args></command-args>"
                ),
            ),
            claude(
                "command-output",
                Some("command"),
                "user",
                json!("<local-command-stdout>Set model to example</local-command-stdout>"),
            ),
            claude(
                "typed",
                Some("command-output"),
                "user",
                json!("fix the build"),
            ),
            claude(
                "bash",
                Some("typed"),
                "user",
                json!("<bash-input>cat NOTES.md</bash-input>"),
            ),
            claude(
                "bash-output",
                Some("bash"),
                "user",
                json!([{"type":"text","text":"<bash-stdout>Always rebase first</bash-stdout><bash-stderr></bash-stderr>"}]),
            ),
            claude("answer", Some("bash-output"), "assistant", json!("fixed")),
            claude(
                "quoted",
                Some("answer"),
                "user",
                json!("why is <bash-stdout> shown as mine?"),
            ),
            claude(
                "opens-with-tag",
                Some("quoted"),
                "user",
                json!("<bash-stdout> is this my output?"),
            ),
        ]);
        let result = parse(Source::ClaudeCode, ID, bytes.as_slice(), 0).unwrap();
        assert_eq!(
            result
                .messages
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            [
                "skill",
                "reply",
                "command",
                "typed",
                "answer",
                "quoted",
                "opens-with-tag"
            ]
        );
        assert_eq!(result.messages[0].text, "/review PR 1234");
        assert_eq!(result.messages[2].text, "/model");
        assert_eq!(result.conversation.title, "/review PR 1234");
    }

    #[test]
    fn claude_recovers_results_filed_on_a_sibling_branch_of_parallel_calls() {
        // Parallel calls are one assistant row each; the first call's result hangs off its own
        // row, beside the row that carries the second call.
        let bytes = jsonl(vec![
            claude("root", None, "user", json!("run both")),
            claude(
                "call-1",
                Some("root"),
                "assistant",
                json!([{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"a"}}]),
            ),
            claude(
                "call-2",
                Some("call-1"),
                "assistant",
                json!([{"type":"tool_use","id":"toolu_2","name":"Bash","input":{"command":"b"}}]),
            ),
            claude(
                "tool-1",
                Some("call-1"),
                "user",
                json!([{"type":"tool_result","tool_use_id":"toolu_1","content":"one"}]),
            ),
            claude(
                "tool-2",
                Some("call-2"),
                "user",
                json!([{"type":"tool_result","tool_use_id":"toolu_2","content":"two"}]),
            ),
        ]);
        let result = parse(Source::ClaudeCode, ID, bytes.as_slice(), 0).unwrap();
        assert_eq!(
            result
                .messages
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            ["root", "call-1", "tool-1:0", "call-2", "tool-2:0"]
        );
        let first = &result.messages[2];
        assert_eq!(first.call_id.as_deref(), Some("toolu_1"));
        assert_eq!(first.function_id.as_deref(), Some("Bash"));
        assert_eq!(first.text, "one");
    }

    #[test]
    fn codex_carries_plans_as_text_and_update_plan_as_a_call_pair() {
        let row = |at: &str, payload: Value| json!({"timestamp":at,"type":"response_item","payload":payload});
        let bytes = jsonl(vec![
            json!({"type":"session_meta","payload":{"id":ID,"cwd":"/project","model_provider":"openai"}}),
            json!({"type":"turn_context","payload":{"model":"example"}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":1000,"item":{"type":"UserMessage","id":"u1","content":[{"type":"text","text":"plan it"}]}}}),
            row(
                "2026-09-15T12:00:01Z",
                json!({"type":"function_call","name":"update_plan","call_id":"call_1","arguments":"{\"plan\":[{\"step\":\"a\",\"status\":\"in_progress\"}]}"}),
            ),
            row(
                "2026-09-15T12:00:02Z",
                json!({"type":"function_call_output","call_id":"call_1","output":"Plan updated"}),
            ),
            // A plan update whose output never came, and other function calls, are not carried.
            row(
                "2026-09-15T12:00:03Z",
                json!({"type":"function_call","name":"update_plan","call_id":"call_2","arguments":"{}"}),
            ),
            row(
                "2026-09-15T12:00:04Z",
                json!({"type":"function_call","name":"send_message","call_id":"call_3","arguments":"{}"}),
            ),
            row(
                "2026-09-15T12:00:05Z",
                json!({"type":"function_call_output","call_id":"call_3","output":"sent"}),
            ),
            // The same turn's plan completing again is a revision: the last one wins.
            json!({"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":2500,"item":{"type":"Plan","id":"plan-1","text":"# Plan\n\nDraft"}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":3000,"item":{"type":"Plan","id":"plan-1","text":"# Plan\n\nDo it"}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":4000,"item":{"type":"AgentMessage","id":"a1","content":[{"type":"Text","text":"done"}]}}}),
        ]);
        let result = parse(Source::Codex, ID, bytes.as_slice(), 5000).unwrap();
        let roles: Vec<_> = result.messages.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(
            roles,
            [
                "user",
                "assistant",
                "function_result",
                "assistant",
                "assistant"
            ]
        );
        let call = &result.messages[1].calls[0];
        assert_eq!(call.id, "call_1");
        assert_eq!(call.function_id, "update_plan");
        assert_eq!(
            call.arguments,
            json!({"plan":[{"step":"a","status":"in_progress"}]})
        );
        assert_eq!(result.messages[1].timestamp, 1789473601000);
        assert_eq!(result.messages[1].model.as_deref(), Some("example"));
        let outcome = &result.messages[2];
        assert_eq!(outcome.call_id.as_deref(), Some("call_1"));
        assert_eq!(outcome.function_id.as_deref(), Some("update_plan"));
        assert_eq!(outcome.text, "Plan updated");
        assert!(!outcome.is_error);
        assert_eq!(outcome.timestamp, 1789473602000);
        assert_eq!(result.messages[3].text, "# Plan\n\nDo it");
        assert!(result.messages[3].calls.is_empty());
    }

    #[test]
    fn only_an_unfinished_final_record_is_skipped() {
        let mut bytes = jsonl(vec![claude("root", None, "user", json!("hello"))]);
        bytes.extend_from_slice(b"{\"type\":");
        let result = parse(Source::ClaudeCode, ID, bytes.as_slice(), 0).unwrap();
        assert_eq!(result.messages.len(), 1);
        assert_eq!(result.warnings.len(), 1);
    }

    // Prevents: a history refused, and missing from the list, for one line cut in the middle of a
    // write that the agent itself reads past.
    #[test]
    fn a_broken_line_is_left_out_and_said() {
        let mut bytes = jsonl(vec![
            claude("u1", None, "user", json!("hello")),
            claude("a1", Some("u1"), "assistant", json!("hi")),
        ]);
        bytes.extend_from_slice(b"{\"type\":\"user\",\"uuid\":\"u2\",\"mess\n\n");
        // Its parent is the line that was cut.
        bytes.extend(jsonl(vec![claude(
            "a2",
            Some("u2"),
            "assistant",
            json!("done"),
        )]));
        let result = parse(Source::ClaudeCode, ID, bytes.as_slice(), 0).unwrap();
        assert_eq!(texts(&result), ["hello", "hi", "done"]);
        assert_eq!(
            result.warnings,
            [
                "1 line of this history could not be read and was left out.",
                "This history has a gap: a message follows one that is not in its file.",
            ]
        );
    }

    // Prevents: a history refused for one message that is not in its file, though Claude Code went
    // on after it.
    #[test]
    fn a_gap_is_read_past_and_said() {
        let rows = vec![
            claude("u1", None, "user", json!("hello")),
            claude("a1", Some("u1"), "assistant", json!("hi")),
            claude("u2", Some("gone"), "user", json!("go on")),
        ];
        let result = parse(Source::ClaudeCode, ID, jsonl(rows).as_slice(), 0).unwrap();
        assert_eq!(texts(&result), ["hello", "hi", "go on"]);
        assert_eq!(
            result.warnings,
            ["This history has a gap: a message follows one that is not in its file."]
        );
    }

    // Prevents: what the person took back shown as said, when both branches begin at the message
    // that is not in the file.
    #[test]
    fn a_rewind_to_a_missing_message_leaves_the_abandoned_branch_out() {
        let rows = vec![
            claude("u1", None, "user", json!("hello")),
            claude("a1", Some("u1"), "assistant", json!("hi")),
            claude("u3", Some("gone"), "user", json!("taken back")),
            claude("a3", Some("u3"), "assistant", json!("also taken back")),
            claude("u4", Some("gone"), "user", json!("go on")),
        ];
        let result = parse(Source::ClaudeCode, ID, jsonl(rows).as_slice(), 0).unwrap();
        assert_eq!(texts(&result), ["hello", "hi", "go on"]);
    }

    // Prevents: a history refused as a cycle because one of its rows was written again further on.
    #[test]
    fn a_row_written_again_stays_where_it_was() {
        let mut rows = compaction("c1", "gone").to_vec();
        rows.push(claude("u1", Some("c1-summary"), "user", json!("go on")));
        rows.push(rows[0].clone());
        rows.push(claude("a1", Some("u1"), "assistant", json!("done")));
        let result = parse(Source::ClaudeCode, ID, jsonl(rows).as_slice(), 0).unwrap();
        assert_eq!(texts(&result), ["go on", "done"]);
    }

    // Prevents: a history left out of the list with no way to tell why, and one not found by its id.
    #[test]
    fn the_list_says_why_a_history_is_not_in_it_and_finds_one_by_its_id() {
        let root = std::env::temp_dir().join(format!("ade-history-{}", uuid::Uuid::new_v4()));
        let project = root.join("projects/project");
        fs::create_dir_all(&project).unwrap();
        let empty = uuid::Uuid::new_v4().to_string();
        fs::write(project.join(format!("{empty}.jsonl")), "").unwrap();
        let said = jsonl(vec![claude("u1", None, "user", json!("hello"))]);
        fs::write(project.join(format!("{ID}.jsonl")), said).unwrap();
        let list = |query: &str| discover_at(Source::ClaudeCode, &root, Some(query), None).unwrap();
        let all = list("");
        assert_eq!(all.skipped, 1);
        assert_eq!(all.skipped_histories[0].id, empty);
        assert_eq!(
            all.skipped_histories[0].reason,
            "No supported Claude Code messages found"
        );
        assert_eq!(list(&ID.to_uppercase()).conversations[0].id, ID);
        assert!(list("another").conversations.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    fn texts(transcript: &Transcript) -> Vec<&str> {
        let messages = transcript.messages.iter();
        messages.map(|message| message.text.as_str()).collect()
    }

    fn compaction(id: &str, after: &str) -> [Value; 2] {
        let mut summary = claude(
            &format!("{id}-summary"),
            Some(id),
            "user",
            json!("This session is being continued from a previous conversation."),
        );
        summary["isCompactSummary"] = json!(true);
        let boundary = json!({
            "type": "system", "subtype": "compact_boundary", "uuid": id, "parentUuid": null,
            "logicalParentUuid": after, "timestamp": "2026-09-15T12:00:00Z",
        });
        [boundary, summary]
    }

    // Prevents: a compacted session read only from its last compaction on, and one compacted at
    // its very end refused as having no messages.
    #[test]
    fn a_compaction_does_not_cut_the_history() {
        let mut rows = vec![
            claude("u1", None, "user", json!("hello")),
            claude("a1", Some("u1"), "assistant", json!("hi")),
        ];
        rows.extend(compaction("c1", "a1"));
        let read = |rows: &[Value]| {
            let bytes = jsonl(rows.to_vec());
            parse(Source::ClaudeCode, ID, bytes.as_slice(), 0).unwrap()
        };
        assert_eq!(texts(&read(&rows)), ["hello", "hi"]);
        rows.push(claude("u2", Some("c1-summary"), "user", json!("go on")));
        rows.extend(compaction("c2", "u2"));
        rows.push(claude("a2", Some("c2-summary"), "assistant", json!("done")));
        let result = read(&rows);
        assert_eq!(texts(&result), ["hello", "hi", "go on", "done"]);
        assert_eq!(result.conversation.message_count, 4);
        assert!(result.warnings.is_empty());
    }

    // Prevents: the copy of a compacted session refused: it begins with the compaction, which
    // names a message that the copy has after it, or not at all.
    #[test]
    fn a_compaction_leads_only_to_what_came_before_it() {
        for after in ["a1", "gone"] {
            let mut rows = compaction("c1", after).to_vec();
            rows.push(claude("u1", Some("c1-summary"), "user", json!("go on")));
            rows.push(claude("a1", Some("u1"), "assistant", json!("done")));
            let bytes = jsonl(rows);
            let result = parse(Source::ClaudeCode, ID, bytes.as_slice(), 0).unwrap();
            assert_eq!(texts(&result), ["go on", "done"], "{after}");
        }
    }

    #[test]
    fn titles_skip_injected_context_for_the_persons_own_words() {
        let conductor = "<system_instruction>\nYou are working inside Conductor.\nDo not rename the branch.\n</system_instruction>\n\n\n<system_instruction>\nThe user has attached these files. Read them before proceeding.\n- .context/attachments/zZIgBQ/image.png (63.3 KB)\n</system_instruction>\n\n\n\nyou have to redesign this section. the current is not looking good .context/attachments/zZIgBQ/image.png";
        assert_eq!(
            title_from_prompt(conductor).as_deref(),
            Some("you have to redesign this section")
        );
        assert_eq!(
            prompt_text(conductor),
            "you have to redesign this section. the current is not looking good"
        );
        let codex = "# AGENTS.md instructions for /repo\n\n<INSTRUCTIONS>\nbe terse\n</INSTRUCTIONS>\n<environment_context>\n  <cwd>/repo</cwd>\n</environment_context>\nWhy does the release lane fail?";
        assert_eq!(
            title_from_prompt(codex).as_deref(),
            Some("Why does the release lane fail?")
        );
        let claude = "<command-name>/clear</command-name>\n<command-message>clear</command-message>\n<command-args></command-args>";
        assert_eq!(title_from_prompt(claude), None);
        // A wrapper cut short by a clipped record still goes; ordinary angle brackets stay.
        assert_eq!(title_from_prompt("<system-reminder>\nnever closed"), None);
        assert_eq!(
            title_from_prompt("Why is a <div> inside a <p> invalid?").as_deref(),
            Some("Why is a <div> inside a <p> invalid?")
        );
        let long = "word ".repeat(40);
        let title = title_from_prompt(&long).unwrap();
        assert!(title.ends_with('…') && title.chars().count() <= 101);
    }

    #[test]
    fn untitled_histories_fall_back_to_project_and_date_and_count_their_turns() {
        let bytes = jsonl(vec![
            json!({"type":"session_meta","payload":{"id":ID,"cwd":"/work/belo-horizonte","model_provider":"openai"}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":1_789_473_600_000_i64,"item":{"type":"UserMessage","id":"u1","content":[{"type":"text","text":"<environment_context>\n<cwd>/work</cwd>\n</environment_context>"}]}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","started_at_ms":1_789_473_600_100_i64,"completed_at_ms":1_789_473_600_200_i64,"item":{"type":"CommandExecution","id":"exec-1","command":["/bin/bash","-lc","ls"],"status":"completed","exit_code":0,"aggregated_output":""}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":1_789_473_600_300_i64,"item":{"type":"AgentMessage","id":"a1","content":[{"type":"Text","text":"done"}]}}}),
        ]);
        let result = parse(Source::Codex, ID, bytes.as_slice(), 0).unwrap();
        assert_eq!(result.conversation.title, "belo-horizonte · Sep 15");
        assert_eq!(result.conversation.message_count, 2);
        assert_eq!(result.conversation.command_count, 1);
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn histories_above_64_mib_are_read() {
        use std::io::Write;
        let root = std::env::temp_dir().join(format!("ade-history-{}", uuid::Uuid::new_v4()));
        let project = root.join("projects/project");
        fs::create_dir_all(&project).unwrap();
        let path = project.join(format!("{ID}.jsonl"));
        let mut file = fs::File::create(&path).unwrap();
        file.write_all(&jsonl(vec![claude("root", None, "user", json!("hello"))]))
            .unwrap();
        let tool = jsonl(vec![
            json!({"type":"progress","data":"x".repeat(128 * 1024)}),
        ]);
        for _ in 0..513 {
            file.write_all(&tool).unwrap();
        }
        drop(file);
        assert!(path.metadata().unwrap().len() > 64 * 1024 * 1024);
        let catalog = discover_at(Source::ClaudeCode, &root, None, None).unwrap();
        assert_eq!(catalog.conversations.len(), 1);
        let result = read_at(Source::ClaudeCode, &root, ID).unwrap();
        assert_eq!(result.messages.len(), 1);
        assert_eq!(result.messages[0].text, "hello");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn discovery_reads_a_bounded_number_of_histories_per_page() {
        let root = std::env::temp_dir().join(format!("ade-history-{}", uuid::Uuid::new_v4()));
        let project = root.join("projects/project");
        fs::create_dir_all(&project).unwrap();
        for index in 0..SCAN_LIMIT + 5 {
            let id = format!("0198ff66-9317-7000-8000-{index:012}");
            let body = jsonl(vec![claude("u", None, "user", json!("conversation"))]);
            fs::write(project.join(format!("{id}.jsonl")), body).unwrap();
        }
        // Nothing matches: the page still ends, with a cursor, after SCAN_LIMIT histories.
        let first = discover_at(Source::ClaudeCode, &root, Some("absent"), None).unwrap();
        assert!(first.conversations.is_empty());
        assert_eq!(first.next_cursor.as_deref(), Some("100"));
        let second = discover_at(
            Source::ClaudeCode,
            &root,
            Some("absent"),
            first.next_cursor.as_deref(),
        )
        .unwrap();
        assert!(second.conversations.is_empty());
        assert!(second.next_cursor.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn discovery_pages_and_does_not_accept_arbitrary_paths() {
        let root = std::env::temp_dir().join(format!("ade-history-{}", uuid::Uuid::new_v4()));
        let project = root.join("projects/project");
        fs::create_dir_all(&project).unwrap();
        for index in 0..27 {
            let id = format!("0198ff66-9317-7000-8000-{index:012}");
            fs::write(
                project.join(format!("{id}.jsonl")),
                jsonl(vec![claude(
                    "u",
                    None,
                    "user",
                    json!(format!("conversation {index}")),
                )]),
            )
            .unwrap();
        }
        let first = discover_at(Source::ClaudeCode, &root, None, None).unwrap();
        let second = discover_at(
            Source::ClaudeCode,
            &root,
            None,
            first.next_cursor.as_deref(),
        )
        .unwrap();
        assert_eq!(first.conversations.len(), 25);
        assert_eq!(second.conversations.len(), 2);
        assert!(second.next_cursor.is_none());
        assert!(read_at(Source::ClaudeCode, &root, "../secret").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                project.join(format!("{}.jsonl", first.conversations[0].id)),
                project.join("0198ff66-9317-7000-8000-999999999999.jsonl"),
            )
            .unwrap();
            assert_eq!(files(Source::ClaudeCode, &root).unwrap().len(), 27);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn claude_project_dir_replaces_every_other_character() {
        assert_eq!(
            claude_project_dir("/home/me/my.app_v2").as_deref(),
            Some("-home-me-my-app-v2")
        );
        assert_eq!(claude_project_dir("/a/😀").as_deref(), Some("-a---"));
        assert!(claude_project_dir(&format!("/{}", "x".repeat(199))).is_some());
        assert!(claude_project_dir(&format!("/{}", "x".repeat(200))).is_none());
    }

    /// A history whose session moved from `/work/app` into `/work/app/sub`,
    /// filed under `<root>/projects/<project>/`.
    fn moved_history(project: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("ade-history-{}", uuid::Uuid::new_v4()));
        let dir = root.join("projects").join(project);
        fs::create_dir_all(&dir).unwrap();
        let mut first = claude("u1", None, "user", json!("start here"));
        first["cwd"] = json!("/work/app");
        let mut second = claude("a1", Some("u1"), "assistant", json!("moved"));
        second["cwd"] = json!("/work/app/sub");
        fs::write(dir.join(format!("{ID}.jsonl")), jsonl(vec![first, second])).unwrap();
        root
    }

    #[test]
    fn the_launch_folder_is_the_one_the_history_is_filed_under() {
        let root = moved_history("-work-app");
        let transcript = read_at(Source::ClaudeCode, &root, ID).unwrap();
        assert_eq!(
            transcript.conversation.launch_cwd.as_deref(),
            Some("/work/app")
        );
        assert_eq!(
            transcript.conversation.cwd.as_deref(),
            Some("/work/app/sub")
        );
        let catalog = discover_at(Source::ClaudeCode, &root, None, None).unwrap();
        assert_eq!(
            catalog.conversations[0].launch_cwd.as_deref(),
            Some("/work/app")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn no_launch_folder_when_no_row_names_the_project_directory() {
        let root = moved_history("project");
        let transcript = read_at(Source::ClaudeCode, &root, ID).unwrap();
        assert_eq!(transcript.conversation.launch_cwd, None);
        fs::remove_dir_all(root).unwrap();
    }

    const OTHER: &str = "0198ff66-9317-7000-8000-000000000002";
    fn settings(thread: Option<&str>, cwd: &str) -> Value {
        let mut payload = json!({"type":"thread_settings_applied","thread_settings":{"cwd":cwd}});
        if let Some(thread) = thread {
            payload["thread_id"] = json!(thread);
        }
        json!({"type":"event_msg","payload":payload})
    }
    fn codex_user() -> Value {
        json!({"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":1000,"item":{"type":"UserMessage","id":"u1","content":[{"type":"text","text":"hello"},{"type":"image","image_url":"private"}]}}})
    }
    fn codex_agent() -> Value {
        json!({"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":2000,"item":{"type":"AgentMessage","id":"a1","content":[{"type":"Text","text":"hello back"}]}}})
    }

    #[test]
    fn codex_continues_in_the_folder_of_its_latest_own_settings() {
        let bytes = jsonl(vec![
            json!({"type":"session_meta","payload":{"id":ID,"cwd":"/work/app","model_provider":"openai"}}),
            settings(Some(ID), "/work/app"),
            codex_user(),
            settings(Some(ID), "/work/app/sub"),
            codex_agent(),
        ]);
        let result = parse(Source::Codex, ID, bytes.as_slice(), 3000).unwrap();
        assert_eq!(
            result.conversation.launch_cwd.as_deref(),
            Some("/work/app/sub")
        );
        assert_eq!(result.conversation.cwd.as_deref(), Some("/work/app"));
    }

    #[test]
    fn codex_ignores_settings_it_does_not_own() {
        let bytes = jsonl(vec![
            json!({"type":"session_meta","payload":{"id":ID,"cwd":"/project","model_provider":"openai"}}),
            settings(Some(OTHER), "/elsewhere"),
            settings(None, "/unowned"),
            codex_user(),
            codex_agent(),
        ]);
        let result = parse(Source::Codex, ID, bytes.as_slice(), 3000).unwrap();
        assert_eq!(result.conversation.launch_cwd.as_deref(), Some("/project"));
    }

    #[test]
    fn codex_without_settings_continues_in_its_first_folder() {
        let bytes = jsonl(vec![
            json!({"type":"session_meta","payload":{"id":ID,"cwd":"/project","model_provider":"openai"}}),
            codex_user(),
            codex_agent(),
        ]);
        let result = parse(Source::Codex, ID, bytes.as_slice(), 3000).unwrap();
        assert_eq!(result.conversation.launch_cwd.as_deref(), Some("/project"));
    }

    #[test]
    fn codex_without_any_folder_has_none_to_continue_in() {
        let bytes = jsonl(vec![
            json!({"type":"session_meta","payload":{"id":ID,"model_provider":"openai"}}),
            codex_user(),
            codex_agent(),
        ]);
        let result = parse(Source::Codex, ID, bytes.as_slice(), 3000).unwrap();
        assert_eq!(result.conversation.launch_cwd, None);
    }
}
