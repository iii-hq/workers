//! `harness::context-items` (chat-projects D10): what a conversation has
//! gathered, for the context pane every client draws the same way —
//! subagents, pull requests, links, attachments and images, newest first.
//!
//! The rules are ported from the ADE's `chat-aside.ts` (`collectChatLinks`,
//! `parsePullRequestUrl`, `collectChatFiles`, `collectChatImages`) and its
//! tests moved with them (below). The transcript is read in pages through
//! `session::messages-range`; an in-memory index per session, keyed by
//! `message_count` (an LRU of [`INDEX_SESSIONS`] sessions weighing
//! [`INDEX_WEIGHT`] at most), keeps what each entry contributed, so a later
//! call scans only the entries added since (plus the last one, which may have
//! been streaming), and an unchanged session is read from it as it is.
//!
//! `files` (chat-ux W2.1) comes from the same scan, over this conversation
//! and its subagents ([`files`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::session::{SessionClient, SessionSummary};
use crate::deps::Deps;
use crate::error::HarnessError;

pub const CONTEXT_ITEMS_ID: &str = "harness::context-items";
pub const CONTEXT_ITEMS_DESC: &str = "Internal control-plane: what a conversation gathered, newest first — its subagents, \
     pull requests (with their state when the github worker is present), links (named in what was \
     said, or pages it and its subagents fetched with web::fetch), attachments and images sent and \
     received, its side chats, and the files it and its subagents read, created, edited, deleted or \
     moved — for the context pane.";

pub const MAX_LINKS: usize = 200;
pub const MAX_ATTACHMENTS: usize = 100;
pub const MAX_IMAGES: usize = 200;
/// Sessions whose index stays in memory.
const INDEX_SESSIONS: usize = 256;
/// The most the indexes in memory weigh together, in entries kept plus the
/// items they hold (one is about 160 bytes): past it the least recently used
/// go. A single session heavier than this stays, alone.
const INDEX_WEIGHT: usize = 400_000;
/// How long the shell's turn log and the read ledger one call read serve the
/// next calls while the conversation or a subagent of it works, or changed
/// within [`INPUTS_SETTLE_MS`].
const INPUTS_TTL: Duration = Duration::from_secs(3);
/// How long a conversation and its subagents must have been idle and
/// unchanged for its turn log and ledger to be settled: they then serve
/// every call until one of them changes. The ide still gives a session the
/// writes its workspace watch sees up to about 2.5 s after its last call.
const INPUTS_SETTLE_MS: i64 = 10_000;
/// Conversations whose turn log and ledger stay in memory.
const INPUTS_SESSIONS: usize = 64;
/// Turn files and stale paths they hold together, at most.
const INPUTS_WEIGHT: usize = 50_000;
/// Transcript page size for `session::messages-range`.
const PAGE: u64 = 200;
/// How long one PR's reading stays fresh.
const PR_TTL: Duration = Duration::from_secs(120);
/// The most one call waits for PR readings.
const PR_BUDGET: Duration = Duration::from_secs(3);
/// PRs read per call (the newest).
const PR_READS: usize = 20;
/// Descendants counted per subagent before stopping.
const DESCENDANTS_CAP: usize = 1000;
/// Subagent transcripts scanned for `files` (the most recently active).
const FILES_SESSIONS: usize = 32;
/// Session metadata key: the PRs the user dismissed from the pane (the ADE's).
pub const DISMISSED_PRS_KEY: &str = "context_dismissed_prs";

// ── wire shapes ──

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ContextItemsRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubagentItem {
    pub session_id: String,
    pub title: String,
    /// `running`, `done` or `failed`.
    pub status: String,
    /// The subagent asked a question the person has yet to answer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub awaiting_answer: bool,
    /// A more specific state when the status alone would mislead: `stopped`, `queued` or `waiting`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// Who started it, for nested subagents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// A fork inherits its source's spawn link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<String>,
    /// The `subagent_display` label (for example "Explore").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    pub started_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<i64>,
    /// Sessions below this one (its own subagents and theirs).
    pub descendants: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PullRequestItem {
    /// `owner/name`, lower case.
    pub repo: String,
    pub number: u64,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// `open`, `draft`, `merged` or `closed`; absent without the github worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// `passing`, `failing` or `pending`; absent without checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<String>,
    /// The newest entry naming it.
    pub entry_id: String,
    /// `created` (a `github::pr::create` result) or `mentioned`.
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LinkItem {
    pub url: String,
    pub host: String,
    /// The text of a Markdown `[text](url)`, or the first heading of a page
    /// the agent fetched as Markdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The newest entry naming it: for a fetched page, the call's result.
    pub entry_id: String,
    /// Mentions in the conversation.
    pub count: u64,
    /// `text` (named in what was said) or `fetched` (a successful
    /// `web::fetch`, or fetch tool of an ACP agent, of this conversation or
    /// one of its subagents; a URL both named and fetched is `fetched`).
    /// chat-ux W3.4.
    #[serde(default = "text_source")]
    pub source: String,
    /// The subagent conversation that fetched it, when only a subagent did:
    /// `entry_id` is in that conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

fn text_source() -> String {
    LINK_TEXT.into()
}

/// [`LinkItem::source`] of a link named in what was said.
pub const LINK_TEXT: &str = "text";
/// [`LinkItem::source`] of a page the agent fetched.
pub const LINK_FETCHED: &str = "fetched";
const WEB_FETCH: &str = "web::fetch";
/// The fetch tool of an ACP agent (acp-client), whose result is only text.
const AGENT_FETCH: &str = "agent::fetch";
/// The calls of an ACP agent. acp-client completes one where it is while it
/// runs: its kind and its arguments can come after its message was scanned.
const AGENT_CALLS: &str = "agent::";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AttachmentItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<String>,
    pub name: String,
    pub mime: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// `sent` (in a user message) or `received` (in a function result or an
    /// assistant message, in a message another chat sent, or a file the agent
    /// wrote).
    pub direction: String,
    pub entry_id: String,
    /// For a file the agent wrote: its absolute path on the engine's computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImageItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<String>,
    pub mime: String,
    /// `sent` or `received`, by the attachments' rule.
    pub direction: String,
    pub entry_id: String,
    /// The `image` block's index in the entry's message content.
    pub block_index: u64,
}

/// One side chat of the conversation (chat-projects phase 2): the pane row
/// "<title> · 6 messages · 10m", with a dot while a turn runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SideChatItem {
    pub session_id: String,
    /// "Side chat" until its first message names it.
    pub title: String,
    /// Messages added in the side chat since the fork (user, assistant and
    /// function results; 0 while nothing was sent). A side chat forked
    /// before phase 2 records no fork point: all its messages count.
    pub message_count: u64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    /// The conversation's entry it was forked at (`side_chat_fork_point`),
    /// for the mark under that message; absent for a side chat forked
    /// before phase 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_entry_id: Option<String>,
    /// `running`, `done` or `failed`, from its session status (as subagents).
    pub status: String,
    /// A turn is running in it (`status == "running"`).
    pub running: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Truncated {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<bool>,
    /// The files left out past the first 200: how many.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContextItemsResponse {
    pub session_id: String,
    pub message_count: u64,
    pub generated_at_ms: i64,
    pub subagents: Vec<SubagentItem>,
    /// Helpers below the direct ones, newest activity first. Up to 200, always keeping the questions found and their parents. At most 1,000 helpers under each direct one are looked through.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nested_subagents: Vec<SubagentItem>,
    /// The last turn of each subagent, at any depth, of the 200 most
    /// recently active. One that never ran a turn, or whose record can't be
    /// read in time, is left out.
    pub subagent_turns: Vec<turns::SubagentTurn>,
    pub pull_requests: Vec<PullRequestItem>,
    pub links: Vec<LinkItem>,
    pub attachments: Vec<AttachmentItem>,
    pub images: Vec<ImageItem>,
    pub side_chats: Vec<SideChatItem>,
    /// What the conversation and its subagents read, created, edited,
    /// deleted or moved, newest first (chat-ux W2.1).
    pub files: Vec<files::FileItem>,
    pub truncated: Truncated,
}

// ── per-entry extraction (pure) ──

static URL_IN_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"https?://[^\s<>()\[\]{}"'`|\\]+"#).expect("url regex"));
static TRAILING_PUNCTUATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[.,;:!?*_~)'"]+$"#).expect("trailing regex"));
static PR_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://github\.com/([\w.-]+/[\w.-]+)/pull/(\d+)").expect("pr regex")
});
static MARKDOWN_LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[([^\]\n]+)\]\((https?://[^)\s]+)\)").expect("markdown link regex")
});

/// A PR named in the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestRef {
    pub repo: String,
    pub number: u64,
    pub url: String,
}

impl PullRequestRef {
    pub fn key(&self) -> String {
        format!("{}#{}", self.repo, self.number)
    }
}

/// `parsePullRequestUrl`: the PR a GitHub URL names, its repo lower-cased
/// (GitHub names are case-insensitive: one spelling keeps one row) and its
/// URL canonical.
pub fn parse_pull_request_url(url: &str) -> Option<PullRequestRef> {
    let captures = PR_URL.captures(url)?;
    let number: u64 = captures[2].parse().ok()?;
    let repo = captures[1].to_lowercase();
    Some(PullRequestRef {
        url: format!("https://github.com/{repo}/pull/{number}"),
        repo,
        number,
    })
}

/// The http(s) URLs in a text, trailing punctuation trimmed.
pub fn urls_in(text: &str) -> Vec<String> {
    URL_IN_TEXT
        .find_iter(text)
        .map(|found| {
            TRAILING_PUNCTUATION
                .replace(found.as_str(), "")
                .into_owned()
        })
        .collect()
}

/// `[text](url)` titles in a text, by URL.
fn markdown_titles(text: &str) -> HashMap<String, String> {
    MARKDOWN_LINK
        .captures_iter(text)
        .filter_map(|captures| {
            let title = captures[1].trim().to_string();
            let url = TRAILING_PUNCTUATION.replace(&captures[2], "").into_owned();
            (!title.is_empty() && title != url).then_some((url, title))
        })
        .collect()
}

/// The host of an http(s) URL (with its port), or `None`.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    (!host.is_empty()).then(|| host.to_lowercase())
}

/// One link mention, or one page fetched.
#[derive(Debug, Clone, PartialEq)]
struct LinkHit {
    url: String,
    title: Option<String>,
    fetched: bool,
}

/// The page a `web::fetch` result says it read: the URL the response came
/// from (`final_url` after redirects, else the request's) and, for a page
/// read as Markdown, its first heading. `None` for a failed fetch.
fn fetched_page(request_url: &str, markdown: bool, details: &Value) -> Option<LinkHit> {
    if details.get("ok").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    if let Some(status) = details.get("status").and_then(Value::as_u64)
        && !(200..400).contains(&status)
    {
        return None;
    }
    let url = details
        .get("final_url")
        .and_then(Value::as_str)
        .filter(|url| host_of(url).is_some())
        .unwrap_or(request_url)
        .to_string();
    host_of(&url)?;
    let title = details
        .get("body")
        .and_then(Value::as_str)
        .filter(|_| {
            markdown || details.get("transformed").and_then(Value::as_str) == Some("markdown")
        })
        .and_then(first_heading);
    Some(LinkHit {
        url,
        title,
        fetched: true,
    })
}

/// The page an ACP agent's fetch call names: in its input, else in its title
/// ("Fetch https://…"). A search, which has the same kind, names none.
fn agent_fetch_url(arguments: &Value) -> Option<String> {
    let input = arguments.get("input").and_then(Value::as_object);
    let url = input.into_iter().flatten().find_map(|(key, value)| {
        let named = key.eq_ignore_ascii_case("url");
        value.as_str().filter(|_| named).map(str::to_string)
    });
    let title = arguments.get("title").and_then(Value::as_str);
    url.or_else(|| urls_in(title.unwrap_or_default()).into_iter().next())
        .filter(|url| host_of(url).is_some())
}

/// The text of the first ATX heading (`# Title`) of a Markdown body.
fn first_heading(markdown: &str) -> Option<String> {
    markdown.lines().find_map(|line| {
        let line = line.trim_start();
        let hashes = line.chars().take_while(|c| *c == '#').count();
        if hashes == 0 || hashes > 6 {
            return None;
        }
        let rest = &line[hashes..];
        if !rest.starts_with([' ', '\t']) {
            return None;
        }
        let text = rest.trim().trim_end_matches('#').trim();
        (!text.is_empty()).then(|| crate::text::one_line(text, 200))
    })
}

/// One PR mention.
#[derive(Debug, Clone, PartialEq)]
struct PrHit {
    pr: PullRequestRef,
    created: bool,
}

/// A file the agent wrote with a write call, waiting for its result.
#[derive(Debug, Clone, PartialEq)]
struct WrittenFile {
    path: String,
    size: Option<u64>,
}

/// A file call waiting for its result: the host write's files (for
/// attachments) and the files its arguments name.
#[derive(Debug, Clone, PartialEq)]
struct PendingCall {
    /// The entry that holds an [`AGENT_CALLS`] call.
    held_by: Option<String>,
    written: Vec<WrittenFile>,
    function: Option<files::FileFunction>,
    touches: Vec<files::Touch>,
    /// A `web::fetch` or an `agent::fetch`: its request URL and whether it
    /// asked for Markdown.
    fetch: Option<(String, bool)>,
}

/// What one transcript entry contributes.
#[derive(Debug, Clone, Default, PartialEq)]
struct EntryItems {
    entry_id: String,
    /// The message's time.
    at_ms: i64,
    links: Vec<LinkHit>,
    prs: Vec<PrHit>,
    attachments: Vec<AttachmentItem>,
    images: Vec<ImageItem>,
    files: Vec<files::Touch>,
}

impl EntryItems {
    /// What it weighs in the index: itself and each item.
    fn weight(&self) -> usize {
        1 + self.links.len()
            + self.prs.len()
            + self.attachments.len()
            + self.images.len()
            + self.files.len()
    }

    fn is_empty(&self) -> bool {
        self.links.is_empty()
            && self.prs.is_empty()
            && self.attachments.is_empty()
            && self.images.is_empty()
            && self.files.is_empty()
    }
}

/// Host writes only (`collectChatFiles`): a sandbox's paths do not open on
/// the engine's computer.
fn is_write_call(function_id: &str) -> bool {
    matches!(function_id, "shell::fs::write" | "fs::write")
}

const PR_CREATE: &str = "github::pr::create";

/// The real target and arguments of a call block (an `agent_call` wrapper
/// names its target in `function` and its arguments in `payload`).
fn call_target(function_id: &str, arguments: &Value) -> (String, Value) {
    if crate::policy::is_agent_call_name(function_id)
        && let Some(target) = arguments.get("function").and_then(Value::as_str)
    {
        let payload = arguments.get("payload").cloned().unwrap_or(Value::Null);
        let payload = match payload {
            Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::Null),
            other => other,
        };
        return (target.to_string(), payload);
    }
    (function_id.to_string(), arguments.clone())
}

fn written_files(arguments: &Value) -> Vec<WrittenFile> {
    let entries: Vec<&Value> = match arguments.get("files").and_then(Value::as_array) {
        Some(files) => files.iter().collect(),
        None => vec![arguments],
    };
    entries
        .into_iter()
        .filter_map(|entry| {
            let path = entry.get("path")?.as_str()?;
            path.starts_with('/').then(|| WrittenFile {
                path: path.to_string(),
                size: entry
                    .get("content")
                    .and_then(Value::as_str)
                    .map(|content| content.len() as u64),
            })
        })
        .collect()
}

/// A MIME type from a file name, for files the agent wrote.
pub fn mime_of(name: &str) -> &'static str {
    let extension = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "md" | "markdown" => "text/markdown",
        "txt" | "log" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "yaml" | "yml" => "application/yaml",
        "toml" => "application/toml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "js" | "mjs" => "text/javascript",
        "ts" | "tsx" => "text/typescript",
        "rs" => "text/x-rust",
        "py" => "text/x-python",
        "sh" => "text/x-shellscript",
        _ => "application/octet-stream",
    }
}

fn block_text(block: &Value) -> Option<&str> {
    (block.get("type")?.as_str()? == "text")
        .then(|| block.get("text")?.as_str())
        .flatten()
}

/// Extract one transcript item (a `session::messages-range` item). `pending`
/// carries file calls from an assistant entry to their results.
fn scan_entry(item: &Value, pending: &mut HashMap<String, PendingCall>) -> EntryItems {
    let entry_id = item
        .get("entry_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut out = EntryItems {
        entry_id: entry_id.clone(),
        ..EntryItems::default()
    };
    let Some(message) = item.get("message") else {
        return out;
    };
    out.at_ms = message
        .get("timestamp")
        .and_then(Value::as_i64)
        .unwrap_or_default();
    let role = message
        .get("role")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let empty = Vec::new();
    let content = message
        .get("content")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    // A user message with a `sender` came from another chat, not the person.
    let from_person = role == "user" && item.get("sender").is_none_or(Value::is_null);
    let direction = if from_person { "sent" } else { "received" };

    // Text: links and PRs in what was said (user and assistant only).
    if role == "user" || role == "assistant" {
        for block in content {
            let Some(text) = block_text(block) else {
                continue;
            };
            let titles = markdown_titles(text);
            for url in urls_in(text) {
                match parse_pull_request_url(&url) {
                    Some(pr) => out.prs.push(PrHit { pr, created: false }),
                    None => out.links.push(LinkHit {
                        title: titles.get(&url).cloned(),
                        url,
                        fetched: false,
                    }),
                }
            }
        }
    }

    // Files and images, sent or received, by block.
    if role == "user" || role == "assistant" || role == "function_result" {
        for (index, block) in content.iter().enumerate() {
            match block.get("type").and_then(Value::as_str) {
                Some("file") => {
                    let attachment_id = block
                        .get("attachment_id")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let name = block
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("file")
                        .to_string();
                    let mime = block
                        .get("mime")
                        .and_then(Value::as_str)
                        .unwrap_or_else(|| mime_of(&name))
                        .to_string();
                    out.attachments.push(AttachmentItem {
                        attachment_id,
                        name,
                        mime,
                        size: block.get("size").and_then(Value::as_u64),
                        direction: direction.into(),
                        entry_id: entry_id.clone(),
                        path: None,
                    });
                }
                Some("image") => out.images.push(ImageItem {
                    attachment_id: block
                        .get("attachment_id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    mime: block
                        .get("mime")
                        .and_then(Value::as_str)
                        .unwrap_or("image/png")
                        .to_string(),
                    direction: direction.into(),
                    entry_id: entry_id.clone(),
                    block_index: index as u64,
                }),
                _ => {}
            }
        }
    }

    match role {
        "assistant" => {
            // File calls wait for their results; call arguments are never
            // scanned for links.
            for block in content {
                if block.get("type").and_then(Value::as_str) != Some("function_call") {
                    continue;
                }
                let id = block.get("id").and_then(Value::as_str).unwrap_or_default();
                let function_id = block
                    .get("function_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let arguments = block.get("arguments").cloned().unwrap_or(Value::Null);
                let (target, payload) = call_target(function_id, &arguments);
                let written = if is_write_call(&target) {
                    written_files(&payload)
                } else {
                    Vec::new()
                };
                let function = files::file_function(&target);
                let touches = function
                    .map(|function| files::arg_touches(function, &payload))
                    .unwrap_or_default();
                let fetch = match target.as_str() {
                    WEB_FETCH => payload.get("url").and_then(Value::as_str).map(|url| {
                        let markdown =
                            payload.get("format").and_then(Value::as_str) == Some("markdown");
                        (url.to_string(), markdown)
                    }),
                    AGENT_FETCH => agent_fetch_url(&payload).map(|url| (url, false)),
                    _ => None,
                };
                let held_by = function_id
                    .starts_with(AGENT_CALLS)
                    .then(|| entry_id.clone());
                if !written.is_empty() || function.is_some() || fetch.is_some() || held_by.is_some()
                {
                    pending.insert(
                        id.to_string(),
                        PendingCall {
                            held_by,
                            written,
                            function,
                            touches,
                            fetch,
                        },
                    );
                }
            }
        }
        "function_result" => {
            let function_id = message
                .get("function_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let is_error = message.get("is_error").and_then(Value::as_bool) == Some(true);
            // PRs in any result: created by `github::pr::create`, else mentioned.
            let mut text = content
                .iter()
                .filter_map(block_text)
                .collect::<Vec<_>>()
                .join("\n");
            if let Some(details) = message.get("details").filter(|d| !d.is_null()) {
                text.push('\n');
                text.push_str(&details.to_string());
            }
            let created = function_id == PR_CREATE && !is_error;
            let mut seen = HashSet::new();
            for url in urls_in(&text) {
                if let Some(pr) = parse_pull_request_url(&url)
                    && seen.insert(pr.key())
                {
                    out.prs.push(PrHit { pr, created });
                }
            }
            let call_id = message
                .get("function_call_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let call = pending.remove(call_id);
            if let Some(call) = &call
                && let Some(function) = call.function
            {
                let details = message.get("details").unwrap_or(&Value::Null);
                out.files = files::touches(function, &call.touches, details, is_error);
                if call.touches.is_empty()
                    && function == files::FileFunction::Agent(files::Action::Edited)
                    && !is_error
                {
                    out.files = files::edited_in(&text);
                }
            }
            if let Some(call) = &call
                && let Some((url, markdown)) = &call.fetch
                && !is_error
            {
                out.links.extend(match function_id {
                    AGENT_FETCH => Some(LinkHit {
                        url: url.clone(),
                        title: None,
                        fetched: true,
                    }),
                    _ => fetched_page(
                        url,
                        *markdown,
                        message.get("details").unwrap_or(&Value::Null),
                    ),
                });
            }
            if let Some(call) = call
                && !is_error
            {
                for file in call.written {
                    let name = file
                        .path
                        .rsplit('/')
                        .next()
                        .unwrap_or(&file.path)
                        .to_string();
                    out.attachments.push(AttachmentItem {
                        attachment_id: None,
                        mime: mime_of(&name).to_string(),
                        name,
                        size: file.size,
                        direction: "received".into(),
                        entry_id: entry_id.clone(),
                        path: Some(file.path),
                    });
                }
            }
        }
        _ => {}
    }
    out
}

// ── the index ──

/// What a session's transcript contributed, entry by entry.
#[derive(Debug, Clone, Default, PartialEq)]
struct SessionIndex {
    /// `message_count` / `updated_at` of the session when scanned.
    message_count: u64,
    updated_at: i64,
    scanned: bool,
    /// The newest entry scanned; the next scan starts there again (it may
    /// have been streaming).
    last_entry_id: Option<String>,
    /// Entries that contributed something, oldest first.
    entries: Vec<EntryItems>,
    /// File calls still waiting for their results.
    pending: HashMap<String, PendingCall>,
    /// `pending` as it was before `last_entry_id` was scanned.
    pending_before_last: HashMap<String, PendingCall>,
    /// The entries' [`EntryItems::weight`], summed.
    weight: usize,
    /// What the entries did to files, path by path: built by the first call
    /// that needs it after a change.
    files: FilesMemo,
}

/// [`SessionIndex::files`]' summary, once built. Not part of an index's
/// identity: two indexes of the same entries are equal with or without it.
#[derive(Debug, Clone, Default)]
struct FilesMemo(std::sync::OnceLock<Arc<files::SessionFiles>>);

impl PartialEq for FilesMemo {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl SessionIndex {
    /// What the entries did to files, path by path ([`files::SessionFiles`]),
    /// built once per change of the index.
    fn files(&self) -> &files::SessionFiles {
        self.files.0.get_or_init(|| {
            Arc::new(files::SessionFiles::from_touches(
                self.entries.iter().flat_map(|entry| {
                    entry
                        .files
                        .iter()
                        .map(move |touch| (entry.at_ms, touch, entry.entry_id.as_str()))
                }),
            ))
        })
    }

    /// The entries scanned before `items` that hold an [`AGENT_CALLS`] call
    /// one of `items` is the result of.
    fn holders(&self, items: &[Value]) -> Vec<String> {
        let mut holders: Vec<String> = Vec::new();
        for item in items {
            let message = &item["message"];
            let call = message["function_call_id"]
                .as_str()
                .filter(|_| message["role"] == "function_result")
                .and_then(|id| self.pending.get(id));
            let Some(holder) = call.and_then(|call| call.held_by.as_ref()) else {
                continue;
            };
            let here = items.iter().any(|item| item["entry_id"] == holder.as_str());
            if !here && !holders.contains(holder) {
                holders.push(holder.clone());
            }
        }
        holders
    }

    /// The calls of `entry`, one of [`Self::holders`], as they are now.
    fn read_calls_again(&mut self, entry: &Value) {
        let mut calls = HashMap::new();
        scan_entry(entry, &mut calls);
        for (id, call) in calls {
            for pending in [&mut self.pending, &mut self.pending_before_last] {
                if let Some(held) = pending.get_mut(&id) {
                    *held = call.clone();
                }
            }
        }
    }

    /// Scan `items` (path order). With `rescan_last`, the first item is
    /// the entry scanned last time: what it contributed is replaced.
    fn apply(&mut self, items: &[Value], rescan_last: bool) {
        self.files = FilesMemo::default();
        let mut items = items.iter().peekable();
        if rescan_last
            && let Some(last) = self.last_entry_id.clone()
            && items
                .peek()
                .and_then(|item| item.get("entry_id"))
                .and_then(Value::as_str)
                == Some(last.as_str())
        {
            let mut dropped = 0;
            self.entries.retain(|entry| {
                let keep = entry.entry_id != last;
                if !keep {
                    dropped += entry.weight();
                }
                keep
            });
            self.weight = self.weight.saturating_sub(dropped);
            self.pending = self.pending_before_last.clone();
        }
        for item in items {
            self.pending_before_last = self.pending.clone();
            if let Some(id) = item.get("entry_id").and_then(Value::as_str) {
                self.last_entry_id = Some(id.to_string());
            }
            if crate::clients::session::is_person_only(item) {
                continue;
            }
            let scanned = scan_entry(item, &mut self.pending);
            if !scanned.is_empty() {
                self.weight += scanned.weight();
                self.entries.push(scanned);
            }
        }
        self.scanned = true;
    }
}

/// The in-memory indexes, an LRU of [`INDEX_SESSIONS`] sessions weighing
/// [`INDEX_WEIGHT`] at most. An index is shared, not copied: a call reads an
/// unchanged session's index in place.
#[derive(Clone, Default)]
pub struct ContextIndex {
    inner: Arc<Mutex<IndexCache>>,
    resting: turns::RestingTurns,
}

#[derive(Default)]
struct IndexCache {
    map: HashMap<String, Arc<SessionIndex>>,
    order: VecDeque<String>,
    weight: usize,
    inputs: InputsCache,
}

/// What `files` reads besides the transcripts, per conversation: the
/// shell's turn log and the read ledger's stale paths, as one call read them.
#[derive(Clone)]
struct FilesInputs {
    /// The conversation and its subagents when read ([`tree_state`]).
    key: u64,
    read_at: Instant,
    /// Read while they were all idle and unchanged for [`INPUTS_SETTLE_MS`]:
    /// good until one of them changes. Else for [`INPUTS_TTL`].
    settled: bool,
    turn_files: Arc<Vec<files::TurnFile>>,
    stale: Arc<files::StalePaths>,
}

impl FilesInputs {
    fn weight(&self) -> usize {
        1 + self.turn_files.len() + self.stale.len()
    }

    fn serves(&self, key: u64) -> bool {
        self.key == key && (self.settled || self.read_at.elapsed() < INPUTS_TTL)
    }
}

/// [`FilesInputs`] per conversation: an LRU of [`INPUTS_SESSIONS`] weighing
/// [`INPUTS_WEIGHT`] at most.
#[derive(Default)]
struct InputsCache {
    map: HashMap<String, FilesInputs>,
    order: VecDeque<String>,
    weight: usize,
}

impl InputsCache {
    fn remove(&mut self, session_id: &str) {
        if let Some(inputs) = self.map.remove(session_id) {
            self.order.retain(|id| id != session_id);
            self.weight = self.weight.saturating_sub(inputs.weight());
        }
    }

    fn put(&mut self, session_id: &str, inputs: FilesInputs) {
        self.remove(session_id);
        self.weight += inputs.weight();
        self.map.insert(session_id.to_string(), inputs);
        self.order.push_back(session_id.to_string());
        while self.order.len() > 1
            && (self.order.len() > INPUTS_SESSIONS || self.weight > INPUTS_WEIGHT)
        {
            if let Some(evicted) = self.order.pop_front() {
                self.remove(&evicted);
            }
        }
    }
}

impl IndexCache {
    fn touch(&mut self, session_id: &str) {
        if let Some(at) = self.order.iter().position(|id| id == session_id)
            && let Some(id) = self.order.remove(at)
        {
            self.order.push_back(id);
        }
    }

    fn remove(&mut self, session_id: &str) -> Option<Arc<SessionIndex>> {
        let index = self.map.remove(session_id)?;
        self.order.retain(|id| id != session_id);
        self.weight = self.weight.saturating_sub(index.weight);
        Some(index)
    }
}

impl ContextIndex {
    fn lock(&self) -> std::sync::MutexGuard<'_, IndexCache> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A session's index, made the most recently used.
    fn get(&self, session_id: &str) -> Option<Arc<SessionIndex>> {
        let mut cache = self.lock();
        let index = cache.map.get(session_id).cloned()?;
        cache.touch(session_id);
        Some(index)
    }

    /// Take a session's index out, to change it.
    fn remove(&self, session_id: &str) -> Option<Arc<SessionIndex>> {
        self.lock().remove(session_id)
    }

    fn put(&self, session_id: &str, index: Arc<SessionIndex>) {
        let mut cache = self.lock();
        cache.remove(session_id);
        cache.weight += index.weight;
        cache.map.insert(session_id.to_string(), index);
        cache.order.push_back(session_id.to_string());
        while cache.order.len() > 1
            && (cache.order.len() > INDEX_SESSIONS || cache.weight > INDEX_WEIGHT)
        {
            if let Some(evicted) = cache.order.pop_front() {
                cache.remove(&evicted);
            }
        }
    }

    /// Make a session the most recently used.
    fn touch(&self, session_id: &str) {
        self.lock().touch(session_id);
    }

    /// Drop a deleted session's index.
    pub fn forget(&self, session_id: &str) {
        self.resting.forget(session_id);
        let mut cache = self.lock();
        cache.remove(session_id);
        cache.inputs.remove(session_id);
    }

    /// A conversation's turn log and stale paths, when those read last still
    /// serve the tree in state `key`.
    fn inputs(&self, session_id: &str, key: u64) -> Option<FilesInputs> {
        self.lock()
            .inputs
            .map
            .get(session_id)
            .filter(|inputs| inputs.serves(key))
            .cloned()
    }

    fn put_inputs(&self, session_id: &str, inputs: FilesInputs) {
        self.lock().inputs.put(session_id, inputs);
    }

    /// Conversations whose turn log and ledger are in memory (tests).
    pub fn inputs_len(&self) -> usize {
        self.lock().inputs.map.len()
    }

    /// Sessions indexed now (tests).
    pub fn len(&self) -> usize {
        self.lock().map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What the indexes in memory weigh together.
    pub fn weight(&self) -> usize {
        self.lock().weight
    }
}

/// Add one hit to the link rows (newest first): a new row, or one more
/// mention of a row. A fetch makes the row `fetched`; a hit of this
/// conversation anchors a subagent's row here.
fn add_link(
    links: &mut Vec<LinkItem>,
    link_at: &mut HashMap<String, usize>,
    truncated: &mut Truncated,
    hit: &LinkHit,
    entry_id: &str,
    session_id: Option<&str>,
) {
    match link_at.get(&hit.url) {
        Some(&at) => {
            let row = &mut links[at];
            row.count += 1;
            if row.title.is_none() {
                row.title = hit.title.clone();
            }
            if hit.fetched {
                row.source = LINK_FETCHED.into();
            }
            if session_id.is_none() && row.session_id.is_some() {
                row.session_id = None;
                row.entry_id = entry_id.to_string();
            }
        }
        None => {
            let Some(host) = host_of(&hit.url) else {
                return;
            };
            if links.len() >= MAX_LINKS {
                truncated.links = Some(true);
                return;
            }
            link_at.insert(hit.url.clone(), links.len());
            links.push(LinkItem {
                url: hit.url.clone(),
                host,
                title: hit.title.clone(),
                entry_id: entry_id.to_string(),
                count: 1,
                source: if hit.fetched { LINK_FETCHED } else { LINK_TEXT }.into(),
                session_id: session_id.map(str::to_string),
            });
        }
    }
}

/// A page a subagent fetched, for this conversation's links.
#[derive(Debug, Clone, PartialEq)]
struct ChildLink {
    at_ms: i64,
    entry_id: String,
    session_id: String,
    hit: LinkHit,
}

/// The pages a subagent's scan fetched.
fn fetched_links(index: &SessionIndex, session_id: &str) -> Vec<ChildLink> {
    index
        .entries
        .iter()
        .flat_map(|entry| {
            entry
                .links
                .iter()
                .filter(|hit| hit.fetched)
                .map(move |hit| ChildLink {
                    at_ms: entry.at_ms,
                    entry_id: entry.entry_id.clone(),
                    session_id: session_id.to_string(),
                    hit: hit.clone(),
                })
        })
        .collect()
}

/// This conversation's link rows with its subagents' fetched pages merged
/// in by time, newest first.
fn links_with(index: &SessionIndex, children: &[ChildLink]) -> (Vec<LinkItem>, Option<bool>) {
    let mut hits: Vec<(i64, &str, Option<&str>, &LinkHit)> = index
        .entries
        .iter()
        .rev()
        .flat_map(|entry| {
            entry
                .links
                .iter()
                .map(move |hit| (entry.at_ms, entry.entry_id.as_str(), None, hit))
        })
        .collect();
    hits.extend(children.iter().map(|child| {
        (
            child.at_ms,
            child.entry_id.as_str(),
            Some(child.session_id.as_str()),
            &child.hit,
        )
    }));
    hits.sort_by_key(|(at_ms, ..)| std::cmp::Reverse(*at_ms));
    let mut links = Vec::new();
    let mut link_at = HashMap::new();
    let mut truncated = Truncated::default();
    for (_, entry_id, session_id, hit) in hits {
        add_link(
            &mut links,
            &mut link_at,
            &mut truncated,
            hit,
            entry_id,
            session_id,
        );
    }
    (links, truncated.links)
}

/// The lists, newest first, from an index and the session's metadata (its
/// dismissed PRs and working folder).
fn aggregate(
    index: &SessionIndex,
    metadata: Option<&serde_json::Map<String, Value>>,
) -> (
    Vec<PullRequestItem>,
    Vec<LinkItem>,
    Vec<AttachmentItem>,
    Vec<ImageItem>,
    Truncated,
) {
    let dismissed: HashSet<String> = metadata
        .and_then(|m| m.get(DISMISSED_PRS_KEY))
        .and_then(Value::as_array)
        .map(|keys| {
            keys.iter()
                .filter_map(Value::as_str)
                .map(str::to_lowercase)
                .collect()
        })
        .unwrap_or_default();
    // A write inside the working folder is among the folder's own changes.
    let inside = metadata
        .and_then(|m| m.get(crate::types::turn::FS_SCOPE_KEY))
        .and_then(|scope| scope.get("root"))
        .and_then(Value::as_str)
        .filter(|root| !root.is_empty())
        .map(|root| format!("{}/", root.trim_end_matches('/')));

    let mut prs: Vec<PullRequestItem> = Vec::new();
    let mut pr_at: HashMap<String, usize> = HashMap::new();
    let mut links: Vec<LinkItem> = Vec::new();
    let mut link_at: HashMap<String, usize> = HashMap::new();
    let mut attachments: Vec<AttachmentItem> = Vec::new();
    let mut attachment_seen: HashSet<String> = HashSet::new();
    let mut images: Vec<ImageItem> = Vec::new();
    let mut truncated = Truncated::default();

    for entry in index.entries.iter().rev() {
        for hit in &entry.prs {
            let key = hit.pr.key();
            if dismissed.contains(&key) {
                continue;
            }
            match pr_at.get(&key) {
                Some(&at) => {
                    if hit.created {
                        prs[at].source = "created".into();
                    }
                }
                None => {
                    pr_at.insert(key, prs.len());
                    prs.push(PullRequestItem {
                        repo: hit.pr.repo.clone(),
                        number: hit.pr.number,
                        url: hit.pr.url.clone(),
                        title: None,
                        state: None,
                        checks: None,
                        entry_id: entry.entry_id.clone(),
                        source: if hit.created { "created" } else { "mentioned" }.into(),
                    });
                }
            }
        }
        for hit in &entry.links {
            add_link(
                &mut links,
                &mut link_at,
                &mut truncated,
                hit,
                &entry.entry_id,
                None,
            );
        }
        for attachment in &entry.attachments {
            if let (Some(path), Some(inside)) = (&attachment.path, &inside)
                && path.starts_with(inside.as_str())
            {
                continue;
            }
            let key = match (&attachment.attachment_id, &attachment.path) {
                (Some(id), _) => format!("a:{id}"),
                (None, Some(path)) => format!("p:{path}"),
                (None, None) => format!("e:{}:{}", entry.entry_id, attachment.name),
            };
            if !attachment_seen.insert(key) {
                continue;
            }
            if attachments.len() >= MAX_ATTACHMENTS {
                truncated.attachments = Some(true);
                continue;
            }
            attachments.push(attachment.clone());
        }
        for image in &entry.images {
            if images.len() >= MAX_IMAGES {
                truncated.images = Some(true);
                break;
            }
            images.push(image.clone());
        }
    }
    (prs, links, attachments, images, truncated)
}

// ── reading the transcript ──

fn messages_of(response: &Value) -> Vec<Value> {
    response
        .get("messages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

async fn newest_entry_id(
    session: &SessionClient,
    session_id: &str,
) -> Result<Option<String>, HarnessError> {
    let response = session
        .call_raw(
            "session::messages-tail",
            json!({ "session_id": session_id, "limit": 1, "include_custom": true,
                    "include_image_data": false }),
        )
        .await?;
    Ok(messages_of(&response)
        .last()
        .and_then(|item| item.get("entry_id"))
        .and_then(Value::as_str)
        .map(str::to_string))
}

async fn first_entry_id(
    session: &SessionClient,
    session_id: &str,
) -> Result<Option<String>, HarnessError> {
    let response = session
        .call_raw(
            "session::messages",
            json!({ "session_id": session_id, "limit": 1, "include_custom": true,
                    "include_image_data": false }),
        )
        .await?;
    Ok(messages_of(&response)
        .first()
        .and_then(|item| item.get("entry_id"))
        .and_then(Value::as_str)
        .map(str::to_string))
}

/// Every entry from `from` to `to` (both inclusive), page by page, into
/// `index`.
async fn scan_range(
    session: &SessionClient,
    session_id: &str,
    from: &str,
    to: &str,
    index: &mut SessionIndex,
    rescan_last: bool,
) -> Result<(), HarnessError> {
    let mut cursor: Option<String> = None;
    let mut first_page = true;
    loop {
        let mut payload = json!({
            "session_id": session_id, "from_entry_id": from, "to_entry_id": to,
            "limit": PAGE, "include_image_data": false,
        });
        if let Some(cursor) = &cursor {
            payload["cursor"] = json!(cursor);
        }
        let response = session.call_raw("session::messages-range", payload).await?;
        let items = messages_of(&response);
        for holder in index.holders(&items) {
            if let Some(entry) = session.entry(session_id, &holder).await? {
                index.read_calls_again(&entry);
            }
        }
        index.apply(&items, rescan_last && first_page);
        first_page = false;
        match response.get("next_cursor").and_then(Value::as_str) {
            Some(next) if !next.is_empty() && cursor.as_deref() != Some(next) => {
                cursor = Some(next.to_string());
            }
            _ => return Ok(()),
        }
    }
}

/// The index of the session `summary` reports, from the cache: as it is when
/// `message_count` and `updated_at` are unchanged; else taken out, brought up
/// to date ([`rescan`]) and put back.
async fn refresh(
    session: &SessionClient,
    summary: &SessionSummary,
    cache: &ContextIndex,
) -> Result<Arc<SessionIndex>, HarnessError> {
    let id = summary.session_id.as_str();
    if let Some(index) = cache.get(id)
        && index.scanned
        && index.message_count == summary.message_count
        && index.updated_at == summary.updated_at
    {
        return Ok(index);
    }
    let index = cache
        .remove(id)
        .map(Arc::unwrap_or_clone)
        .unwrap_or_default();
    let index = Arc::new(rescan(session, summary, index).await?);
    cache.put(id, index.clone());
    Ok(index)
}

/// Bring `index` up to the session: the new entries (and the last one
/// again) when it only grew, everything when its path moved.
async fn rescan(
    session: &SessionClient,
    summary: &SessionSummary,
    mut index: SessionIndex,
) -> Result<SessionIndex, HarnessError> {
    let id = summary.session_id.as_str();
    let Some(newest) = newest_entry_id(session, id).await? else {
        return Ok(SessionIndex {
            message_count: summary.message_count,
            updated_at: summary.updated_at,
            scanned: true,
            ..SessionIndex::default()
        });
    };
    if let Some(last) = index.last_entry_id.clone() {
        match scan_range(session, id, &last, &newest, &mut index, true).await {
            Ok(()) => {
                index.message_count = summary.message_count;
                index.updated_at = summary.updated_at;
                return Ok(index);
            }
            Err(error) => {
                tracing::debug!(session_id = id, %error, "context index rescans from the start");
            }
        }
    }
    index = SessionIndex::default();
    if let Some(first) = first_entry_id(session, id).await? {
        scan_range(session, id, &first, &newest, &mut index, false).await?;
    }
    index.scanned = true;
    index.message_count = summary.message_count;
    index.updated_at = summary.updated_at;
    Ok(index)
}

// ── subagents ──

/// `running`, `done` or `failed`, from the session store's status.
pub fn subagent_status(status: Option<&str>) -> &'static str {
    match status {
        Some("working") => "running",
        Some("error") => "failed",
        _ => "done",
    }
}

fn awaiting_answer(child: &SessionSummary) -> bool {
    child.status.as_deref() == Some("done")
        && child.status_reason.as_deref() == Some(crate::session_status::AWAITING_ANSWER_REASON)
}

fn subagent_item(child: &SessionSummary, descendants: u64) -> SubagentItem {
    let display = child
        .metadata
        .as_ref()
        .and_then(|m| m.get("subagent_display"))
        .and_then(|d| d.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let status = subagent_status(child.status.as_deref());
    SubagentItem {
        session_id: child.session_id.clone(),
        title: if child.title.trim().is_empty() {
            display.clone().unwrap_or_else(|| "Sub-agent".into())
        } else {
            child.title.clone()
        },
        status: status.into(),
        awaiting_answer: awaiting_answer(child),
        phase: match (child.status.as_deref(), child.status_reason.as_deref()) {
            (Some("done"), Some("stopped")) => Some("stopped".into()),
            (Some("working"), Some(crate::session_status::PARKED_PHASE)) => Some("waiting".into()),
            (Some("idle"), _) if child.message_count == 0 => Some("queued".into()),
            (Some("idle"), _) => Some("waiting".into()),
            _ => None,
        },
        parent_session_id: None,
        forked_from: child.forked_from.clone(),
        display,
        started_at_ms: child.created_at,
        ended_at_ms: (status != "running").then_some(child.updated_at),
        descendants,
    }
}

/// The walk lists parents before their children. Count from the leaves up
/// before limiting the rows, so a parent still knows about omitted helpers.
fn nested_subagents(root: &str, descendants: &[Descendant]) -> Vec<SubagentItem> {
    let mut counts = HashMap::<&str, u64>::new();
    let mut parents = HashMap::new();
    let mut nested = Vec::new();
    for child in descendants.iter().rev().map(|d| &d.summary) {
        let Some(parent) = child.meta_str("parent_session_id") else {
            continue;
        };
        if parent == root {
            continue;
        }
        let id = child.session_id.as_str();
        let below = counts.get(id).copied().unwrap_or_default();
        *counts.entry(parent).or_default() += 1 + below;
        parents.insert(id, parent);
        nested.push(child);
    }
    nested.sort_by_key(|child| std::cmp::Reverse(child.updated_at));

    // Reserve complete paths for questions first. A recent helper without
    // its older parent would be unreachable from the conversation.
    let mut keep = HashSet::<&str>::new();
    for child in nested
        .iter()
        .filter(|child| awaiting_answer(child))
        .chain(&nested)
    {
        let asking = awaiting_answer(child);
        if !asking && keep.len() >= turns::AGENTS {
            break;
        }
        let mut path = Vec::new();
        let mut id = child.session_id.as_str();
        while let Some(&parent) = parents.get(id) {
            if keep.contains(id) {
                break;
            }
            path.push(id);
            id = parent;
        }
        if asking || keep.len() + path.len() <= turns::AGENTS {
            keep.extend(path);
        }
    }
    nested
        .into_iter()
        .filter(|child| keep.contains(child.session_id.as_str()))
        .map(|child| {
            let id = child.session_id.as_str();
            let mut item = subagent_item(child, counts.get(id).copied().unwrap_or_default());
            item.parent_session_id = Some(parents[id].to_owned());
            item
        })
        .collect()
}

async fn children(
    session: &SessionClient,
    parent: &str,
) -> Result<Vec<SessionSummary>, HarnessError> {
    Ok(session
        .list_summaries(Some(json!({ "parent_session_id": parent })))
        .await?
        .into_iter()
        .filter(|child| child.meta_str("parent_session_id") == Some(parent))
        .collect())
}

/// A subagent of the conversation, at any depth, for `files`: who it is and
/// the entry of this conversation its work points to.
#[derive(Debug, Clone)]
struct Descendant {
    summary: SessionSummary,
    by: files::FileBy,
    /// The spawn's result in this conversation (of its top-level subagent).
    link_entry_id: Option<String>,
}

/// The entry the spawn of `child` returned in its parent.
fn spawn_entry_id(child: &SessionSummary) -> Option<String> {
    Some(crate::ids::function_result_entry_id(
        child.meta_str("parent_turn_id")?,
        child.meta_str("function_call_id")?,
    ))
}

/// `session::list` calls in flight while [`subagents`] walks the tree.
const LIST_CONCURRENCY: usize = 8;

/// The direct subagents (newest first), and every descendant met on the way:
/// each subagent followed by its own, breadth first. The tree is walked a
/// level at a time, [`LIST_CONCURRENCY`] children lists at once.
async fn subagents(
    session: &SessionClient,
    session_id: &str,
) -> Result<(Vec<SubagentItem>, Vec<Descendant>), HarnessError> {
    use futures_util::stream::{self, StreamExt, TryStreamExt};

    let mut direct = children(session, session_id).await?;
    let mut listed = HashSet::from([session_id.to_owned()]);
    direct.retain(|child| listed.insert(child.session_id.clone()));
    direct.sort_by_key(|child| std::cmp::Reverse(child.created_at));
    // Per direct subagent: its spawn's entry here, what was seen below it,
    // its descendants in breadth-first order.
    let links: Vec<Option<String>> = direct.iter().map(spawn_entry_id).collect();
    let mut expanded = vec![0; direct.len()];
    let mut below: Vec<Vec<Descendant>> = vec![Vec::new(); direct.len()];
    let mut level: Vec<(usize, String)> = direct
        .iter()
        .enumerate()
        .map(|(top, child)| (top, child.session_id.clone()))
        .collect();
    while !level.is_empty() {
        let expand: Vec<(usize, String)> = level
            .into_iter()
            .filter(|(top, _)| {
                expanded[*top] += 1;
                expanded[*top] <= DESCENDANTS_CAP
            })
            .collect();
        let found: Vec<(usize, Vec<SessionSummary>)> = stream::iter(expand)
            .map(|(top, id)| async move { children(session, &id).await.map(|kids| (top, kids)) })
            .buffered(LIST_CONCURRENCY)
            .try_collect()
            .await?;
        level = Vec::new();
        for (top, kids) in found {
            for grandchild in kids {
                if !listed.insert(grandchild.session_id.clone()) {
                    continue;
                }
                level.push((top, grandchild.session_id.clone()));
                below[top].push(Descendant {
                    by: files::FileBy {
                        session_id: grandchild.session_id.clone(),
                        name: grandchild.subagent_name(),
                    },
                    summary: grandchild,
                    link_entry_id: links[top].clone(),
                });
            }
        }
    }
    let mut out = Vec::with_capacity(direct.len());
    let mut descendants = Vec::new();
    for ((child, link_entry_id), below) in direct.iter().zip(links).zip(below) {
        out.push(subagent_item(child, below.len() as u64));
        descendants.push(Descendant {
            summary: child.clone(),
            by: files::FileBy {
                session_id: child.session_id.clone(),
                name: child.subagent_name(),
            },
            link_entry_id,
        });
        descendants.extend(below);
    }
    Ok((out, descendants))
}

// ── files ──

/// The file hits of one scanned transcript: this conversation's (`by`
/// `None`), or a subagent's, pointing at its spawn in this conversation.
/// Tests build [`files::table`], the reference [`files::table_of`] agrees
/// with, from these.
#[cfg(test)]
fn file_hits(
    index: &SessionIndex,
    by: Option<&files::FileBy>,
    link: Option<&str>,
) -> Vec<files::Hit> {
    index
        .entries
        .iter()
        .flat_map(|entry| {
            entry.files.iter().map(move |touch| files::Hit {
                touch: touch.clone(),
                at_ms: entry.at_ms,
                entry_id: link.unwrap_or(&entry.entry_id).to_string(),
                by: by.cloned(),
            })
        })
        .collect()
}

/// The sessions' file summaries for [`files::table_of`]: this
/// conversation's, then its subagents' (pointing at their spawns here).
fn file_sources<'a>(
    index: &'a SessionIndex,
    children: &'a [(Descendant, Arc<SessionIndex>)],
) -> Vec<files::Source<'a>> {
    std::iter::once(files::Source {
        files: index.files(),
        by: None,
        link: None,
    })
    .chain(children.iter().map(|(descendant, child)| files::Source {
        files: child.files(),
        by: Some(&descendant.by),
        link: descendant.link_entry_id.as_deref(),
    }))
    .collect()
}

/// The `files` rows: this conversation's scan, its subagents' (the
/// [`FILES_SESSIONS`] most recently active), the shell's turn log and the
/// read ledger's stale paths, then the line counts of the rows sent. Also
/// the pages those subagents fetched, for `links`.
/// The state of a conversation and its subagents as far as `files` goes:
/// a key that changes with any of them (`message_count`, `updated_at`,
/// `status`), their newest `updated_at`, and whether one of them works.
fn tree_state(summary: &SessionSummary, descendants: &[Descendant]) -> (u64, i64, bool) {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut newest = i64::MIN;
    let mut working = false;
    for session in std::iter::once(summary).chain(descendants.iter().map(|d| &d.summary)) {
        session.session_id.hash(&mut hasher);
        session.message_count.hash(&mut hasher);
        session.updated_at.hash(&mut hasher);
        session.status.hash(&mut hasher);
        newest = newest.max(session.updated_at);
        working |= session.status.as_deref() == Some("working");
    }
    (hasher.finish(), newest, working)
}

/// The shell's turn log and the read ledger's stale paths of the
/// conversation, its tree in `state` ([`tree_state`]): from memory while
/// they still serve ([`FilesInputs`]), else read (and kept when both
/// answered).
async fn files_inputs(
    deps: &Deps,
    session_id: &str,
    (key, newest, working): (u64, i64, bool),
) -> (Arc<Vec<files::TurnFile>>, Arc<files::StalePaths>) {
    if let Some(inputs) = deps.context_items.inputs(session_id, key) {
        return (inputs.turn_files, inputs.stale);
    }
    let read_at = Instant::now();
    let now_ms = crate::types::message::AgentMessage::now_ms();
    let (turn_files, stale) = tokio::join!(
        files::read_turn_files(deps, session_id),
        crate::file_ledger::stale_paths(deps, session_id),
    );
    let read = turn_files.is_some() && stale.is_some();
    let turn_files = Arc::new(turn_files.unwrap_or_default());
    let stale = Arc::new(stale.unwrap_or_default());
    if read {
        deps.context_items.put_inputs(
            session_id,
            FilesInputs {
                key,
                read_at,
                settled: !working && now_ms.saturating_sub(newest) >= INPUTS_SETTLE_MS,
                turn_files: turn_files.clone(),
                stale: stale.clone(),
            },
        );
    }
    (turn_files, stale)
}

async fn files_of(
    deps: &Deps,
    session: &SessionClient,
    summary: &SessionSummary,
    index: &SessionIndex,
    mut descendants: Vec<Descendant>,
) -> (Vec<files::FileItem>, Option<u32>, Vec<ChildLink>) {
    let id = summary.session_id.as_str();
    let state = tree_state(summary, &descendants);
    descendants.sort_by_key(|d| std::cmp::Reverse(d.summary.updated_at));
    let children = async {
        let mut scanned: Vec<(Descendant, Arc<SessionIndex>)> = Vec::new();
        let mut child_links = Vec::new();
        for descendant in descendants.into_iter().take(FILES_SESSIONS) {
            let child_id = descendant.summary.session_id.as_str();
            match refresh(session, &descendant.summary, &deps.context_items).await {
                Ok(child_index) => {
                    child_links.extend(fetched_links(&child_index, child_id));
                    scanned.push((descendant, child_index));
                }
                Err(error) => {
                    tracing::debug!(session_id = child_id, %error, "could not scan a subagent for files");
                }
            }
        }
        (scanned, child_links)
    };
    let ((scanned, child_links), (turn_files, stale)) =
        tokio::join!(children, files_inputs(deps, id, state));
    let root = summary
        .metadata
        .as_ref()
        .and_then(|m| m.get(crate::types::turn::FS_SCOPE_KEY))
        .and_then(|scope| scope.get("root"))
        .and_then(Value::as_str)
        .filter(|root| !root.is_empty())
        .map(str::to_string);
    let mut table = files::table_of(
        &file_sources(index, &scanned),
        &turn_files,
        root.as_deref(),
        &stale,
    );
    files::read_change_counts(deps, &mut table).await;
    (table.rows, table.left, child_links)
}

// ── side chats ──

pub fn side_chat_item(chat: &SessionSummary) -> SideChatItem {
    let status = subagent_status(chat.status.as_deref());
    SideChatItem {
        session_id: chat.session_id.clone(),
        title: if chat.title.trim().is_empty() {
            crate::side_chat::TITLE.into()
        } else {
            chat.title.clone()
        },
        message_count: crate::side_chat::own_message_count(chat),
        created_at_ms: chat.created_at,
        updated_at_ms: chat.updated_at,
        from_entry_id: crate::side_chat::fork_entry_id(chat),
        status: status.into(),
        running: status == "running",
    }
}

/// The conversation's side chats, most recently active first.
async fn side_chats(
    session: &SessionClient,
    session_id: &str,
) -> Result<Vec<SideChatItem>, HarnessError> {
    let mut chats = crate::side_chat::side_chats_of(session, session_id).await?;
    chats.sort_by_key(|chat| std::cmp::Reverse((chat.updated_at, chat.created_at)));
    Ok(chats.iter().map(side_chat_item).collect())
}

// ── pull request state ──

#[derive(Debug, Clone, PartialEq)]
struct PrReading {
    title: Option<String>,
    state: Option<String>,
    checks: Option<String>,
}

/// When a PR was read, and what was read (`None`: the read failed).
type PrCacheEntry = (Instant, Option<PrReading>);

/// PR readings kept: past it, the expired ones go, then the oldest.
const PR_CACHE_MAX: usize = 1_000;

/// Readings by canonical PR URL, each fresh for [`PR_TTL`].
static PR_CACHE: LazyLock<Mutex<HashMap<String, PrCacheEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// `open`, `draft`, `merged` or `closed` from `gh pr view`'s `state`/`isDraft`.
fn pr_state(state: &str, draft: bool) -> &'static str {
    match state.to_ascii_uppercase().as_str() {
        "MERGED" => "merged",
        "CLOSED" => "closed",
        _ if draft => "draft",
        _ => "open",
    }
}

/// One word for a PR's checks from `statusCheckRollup` (check runs carry
/// `status`/`conclusion`, commit statuses `state`): the worst wins.
pub fn summarize_checks(rollup: &[Value]) -> Option<&'static str> {
    if rollup.is_empty() {
        return None;
    }
    let upper = |v: &Value, key: &str| {
        v.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_ascii_uppercase()
    };
    let mut pending = false;
    for check in rollup {
        let conclusion = upper(check, "conclusion");
        let status = upper(check, "status");
        let state = upper(check, "state");
        if matches!(
            conclusion.as_str(),
            "FAILURE" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
        ) || matches!(state.as_str(), "FAILURE" | "ERROR")
        {
            return Some("failing");
        }
        let check_run_open = !status.is_empty() && status != "COMPLETED";
        if check_run_open || matches!(state.as_str(), "PENDING" | "EXPECTED") {
            pending = true;
        }
    }
    Some(if pending { "pending" } else { "passing" })
}

fn parse_pr_view(stdout: &str) -> Option<PrReading> {
    let view: Value = serde_json::from_str(stdout.trim()).ok()?;
    let state = view.get("state").and_then(Value::as_str)?;
    let draft = view
        .get("isDraft")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let rollup = view
        .get("statusCheckRollup")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Some(PrReading {
        title: view
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_string),
        state: Some(pr_state(state, draft).to_string()),
        checks: summarize_checks(&rollup).map(str::to_string),
    })
}

async fn read_pr(iii: Arc<iii_sdk::IIIClient>, url: String) {
    let request = iii_sdk::protocol::CallRequest {
        function_id: "github::exec".into(),
        payload: json!({
            "args": ["pr", "view", url, "--json", "number,title,state,isDraft,statusCheckRollup"],
            "timeout_ms": 20_000,
        }),
        action: None,
        timeout_ms: Some(25_000),
    };
    let reading = match iii.call(request).await {
        Ok(out) => {
            let out = out.get("value").cloned().unwrap_or(out);
            out.get("stdout")
                .and_then(Value::as_str)
                .and_then(parse_pr_view)
        }
        Err(error) => {
            tracing::debug!(%url, %error, "could not read a pull request's state");
            None
        }
    };
    let mut cache = PR_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    remember_pr(&mut cache, url, (Instant::now(), reading), PR_CACHE_MAX);
}

/// Keep `reading` for `url` in a cache of `max` readings at most.
fn remember_pr(
    cache: &mut HashMap<String, PrCacheEntry>,
    url: String,
    reading: PrCacheEntry,
    max: usize,
) {
    if !cache.contains_key(&url) && cache.len() >= max {
        cache.retain(|_, (at, _)| at.elapsed() <= PR_TTL);
        while cache.len() >= max {
            let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(url, _)| url.clone())
            else {
                break;
            };
            cache.remove(&oldest);
        }
    }
    cache.insert(url, reading);
}

/// Fill each PR's state from the cache, reading the stale ones through
/// `github::exec` within [`PR_BUDGET`]; a reading that comes in later fills
/// the cache for the next call.
async fn read_pr_states(deps: &Deps, prs: &mut [PullRequestItem]) {
    if prs.is_empty() || deps.function_known_absent("github::exec").await {
        return;
    }
    let stale: Vec<String> = {
        let cache = PR_CACHE.lock().unwrap_or_else(|p| p.into_inner());
        prs.iter()
            .take(PR_READS)
            .filter(|pr| {
                cache
                    .get(&pr.url)
                    .is_none_or(|(at, _)| at.elapsed() > PR_TTL)
            })
            .map(|pr| pr.url.clone())
            .collect()
    };
    let tasks: Vec<_> = stale
        .into_iter()
        .map(|url| tokio::spawn(read_pr(deps.iii.clone(), url)))
        .collect();
    let _ = tokio::time::timeout(PR_BUDGET, futures_util::future::join_all(tasks)).await;
    let cache = PR_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    for pr in prs.iter_mut() {
        if let Some((_, Some(reading))) = cache.get(&pr.url) {
            pr.title = reading.title.clone();
            pr.state = reading.state.clone();
            pr.checks = reading.checks.clone();
        }
    }
}

// ── the function ──

pub async fn handle(
    deps: &Deps,
    request: ContextItemsRequest,
) -> Result<ContextItemsResponse, HarnessError> {
    let session = deps.session().await;
    let id = request.session_id.as_str();
    let summary = session
        .summary(id)
        .await?
        .ok_or_else(|| HarnessError::InvalidRequest(format!("session {id} does not exist")))?;
    let index = refresh(&session, &summary, &deps.context_items).await?;
    let (mut pull_requests, mut links, attachments, images, mut truncated) =
        aggregate(&index, summary.metadata.as_ref());
    let (subagents, descendants) = subagents(&session, id).await.unwrap_or_else(|error| {
        tracing::warn!(session_id = id, %error, "could not list the subagents");
        (Vec::new(), Vec::new())
    });
    let nested_subagents = nested_subagents(id, &descendants);
    let agents = turns::recent(descendants.iter().map(|d| &d.summary));
    let ((files, files_left, child_links), subagent_turns) = tokio::join!(
        files_of(deps, &session, &summary, &index, descendants),
        turns::read(deps, &deps.context_items.resting, agents),
    );
    truncated.files = files_left;
    if !child_links.is_empty() {
        (links, truncated.links) = links_with(&index, &child_links);
    }
    deps.context_items.touch(id);
    let side_chats = side_chats(&session, id).await.unwrap_or_else(|error| {
        tracing::warn!(session_id = id, %error, "could not list the side chats");
        Vec::new()
    });
    read_pr_states(deps, &mut pull_requests).await;
    Ok(ContextItemsResponse {
        session_id: summary.session_id.clone(),
        message_count: summary.message_count,
        generated_at_ms: crate::types::message::AgentMessage::now_ms(),
        subagents,
        nested_subagents,
        subagent_turns,
        pull_requests,
        links,
        attachments,
        images,
        side_chats,
        files,
        truncated,
    })
}

pub mod files;
pub mod turns;

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
