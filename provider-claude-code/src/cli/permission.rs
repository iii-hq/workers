//! Permission card v2 (permission-requests contract §1, §4): what Claude
//! Code's `PermissionRequest` hook asks, as the card's `permission` object
//! (kind, plain line, details, risk, choices) and the generic question older
//! apps answer; and the person's choice back as the hook's decision.
//!
//! The Always choices come from the hook's `permission_suggestions` only
//! (D12, P9), echoed with their destination rewritten: every suggestion in
//! "This conversation" (`session`), and the `addRules` ones in "This
//! project" (`localSettings`). Claude Code's own dialog applies all of a
//! request's suggestions with its one "don't ask again" option (recorded on
//! 2.1.346, `tests/fixtures/permission`), so the session choice carries them
//! all too: a Write outside the project needs both the folder
//! (`addDirectories`) and the edit mode (`setMode`) not to ask again.

use std::path::Path;

use serde_json::{Map, Value, json};

use crate::cli::js::clip;
use crate::cli::labels::{self, LabelCtx};

/// The `permission` object's contract version.
pub const VERSION: u64 = 2;
/// The most the whole object takes, as compact JSON (contract §1.2).
pub const MAX_BYTES: usize = 12 * 1024;

pub const ALLOW_ONCE: &str = "Allow once";
pub const ALWAYS_SESSION: &str = "Always allow in this conversation";
pub const ALL_EDITS_SESSION: &str = "Allow all edits in this conversation";
pub const ALWAYS_PROJECT: &str = "Always allow in this project";
pub const DENY: &str = "Deny";
/// v1 cards' labels, still taken (contract §1.6).
pub const V1_ALLOW: &str = "Allow";

/// What the hook tells Claude Code when the person denied without a note.
pub const DENIED: &str = "The person denied this in the Chat.";
pub const STOPPED: &str = "The person stopped the turn.";
pub const ENDED: &str = "The turn ended before the person answered.";

/// Where a request is asked: what the card names and measures against.
#[derive(Debug, Clone, Default)]
pub struct Place {
    /// The conversation's folder (Claude Code's project).
    pub cwd: String,
    pub home: Option<String>,
    /// The engine computer's host name.
    pub host: String,
    /// Folders added to the conversation (its session rules), inside too.
    pub dirs: Vec<String>,
    /// MCP tool name parts that read other people's words (O7).
    pub others_content: Vec<String>,
}

impl Place {
    pub fn project_name(&self) -> String {
        let name = labels::basename(&self.cwd);
        if name.is_empty() {
            self.cwd.clone()
        } else {
            name.to_string()
        }
    }

    fn label_ctx(&self) -> LabelCtx {
        LabelCtx {
            cwd: Some(self.cwd.clone()).filter(|c| !c.is_empty()),
            home: self.home.clone(),
        }
    }

    /// Whether `path` (absolute) is outside the project folder and every
    /// added folder.
    pub fn outside(&self, path: &str) -> bool {
        if !path.starts_with('/') || self.cwd.is_empty() {
            return false;
        }
        !std::iter::once(&self.cwd)
            .chain(self.dirs.iter())
            .any(|dir| under(path, dir))
    }
}

/// Whether `path` is `dir` or inside it (both absolute, compared by parts).
fn under(path: &str, dir: &str) -> bool {
    let rel = labels::relative(dir, path);
    rel.is_empty() || !(rel == ".." || rel.starts_with("../") || rel.starts_with('/'))
}

/// One request, as the hook brought it.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub tool: String,
    pub input: Value,
    pub suggestions: Vec<Value>,
    pub request_id: Option<String>,
    pub tool_use_id: Option<String>,
    pub asked_ms: u64,
    /// `{session_id, name}` of the sub-agent that asks.
    pub subagent: Option<Value>,
}

impl Request {
    /// The request in a PermissionRequest hook event.
    pub fn from_event(event: &Value, asked_ms: u64) -> Self {
        Self {
            tool: event["tool_name"].as_str().unwrap_or("tool").to_string(),
            input: if event["tool_input"].is_object() {
                event["tool_input"].clone()
            } else {
                json!({})
            },
            suggestions: event["permission_suggestions"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
            request_id: event[crate::cli::hooks::REQUEST_ID]
                .as_str()
                .map(str::to_string),
            tool_use_id: event["tool_use_id"].as_str().map(str::to_string),
            asked_ms,
            subagent: None,
        }
    }

    fn text(&self, key: &str) -> Option<String> {
        self.input[key]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    /// The file a file tool names.
    fn file(&self) -> Option<String> {
        self.text("file_path")
            .or_else(|| self.text("notebook_path"))
            .or_else(|| self.text("path"))
    }
}

/// `kind` and `kind_label` (contract §1.2).
pub fn kind(tool: &str, exists: bool) -> (&'static str, String) {
    if let Some(rest) = tool.strip_prefix("mcp__") {
        let server = rest.split("__").next().unwrap_or(rest);
        return ("mcp", format!("MCP tool · {}", labels::server_name(server)));
    }
    match tool {
        "Bash" => ("shell", "Bash command".into()),
        "Edit" | "MultiEdit" | "NotebookEdit" => ("edit", "Edit file".into()),
        "Write" if exists => ("write", "Overwrite file".into()),
        "Write" => ("write", "Create file".into()),
        "Read" => ("read", "Read file".into()),
        "Glob" | "Grep" => ("read", "Search files".into()),
        "WebFetch" => ("fetch", "Fetch".into()),
        "WebSearch" => ("search", "Web search".into()),
        "Agent" | "Task" => ("agent", "Sub-agent".into()),
        other => ("other", other.to_string()),
    }
}

/// `text` cut to `max` bytes (on a character boundary), and whether it was.
fn cut(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_string(), false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

/// A JSON value as at most `max` bytes: as it is, or `{truncated, preview, bytes_total}`.
fn small_json(value: &Value, max: usize) -> Value {
    let text = value.to_string();
    if text.len() <= max {
        return value.clone();
    }
    let (preview, _) = cut(&text, max.saturating_sub(64));
    json!({ "truncated": true, "preview": preview, "bytes_total": text.len() })
}

/// The line a diff starts at in `file`: where `old` first shows (1 when it
/// cannot be read or found).
fn start_line(file: &str, old: &str) -> u64 {
    if old.is_empty() {
        return 1;
    }
    let Ok(meta) = std::fs::metadata(file) else {
        return 1;
    };
    if meta.len() > 4 * 1024 * 1024 {
        return 1;
    }
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| {
            text.find(old)
                .map(|at| text[..at].matches('\n').count() as u64 + 1)
        })
        .unwrap_or(1)
}

/// One hunk from an edit's old and new text: the lines both share at the
/// start and the end as context, the rest removed and added.
fn hunk(old: &str, new: &str, start: u64) -> (Value, u64, u64) {
    let a: Vec<&str> = old.split('\n').collect();
    let b: Vec<&str> = new.split('\n').collect();
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let mut lines: Vec<String> = Vec::new();
    lines.extend(a[..head].iter().map(|l| format!(" {l}")));
    lines.extend(a[head..a.len() - tail].iter().map(|l| format!("-{l}")));
    lines.extend(b[head..b.len() - tail].iter().map(|l| format!("+{l}")));
    lines.extend(a[a.len() - tail..].iter().map(|l| format!(" {l}")));
    let removed = (a.len() - head - tail) as u64;
    let added = (b.len() - head - tail) as u64;
    (
        json!({ "old_start": start, "new_start": start, "lines": lines }),
        added,
        removed,
    )
}

fn path_details(req: &Request, place: &Place, ctx: &LabelCtx) -> Map<String, Value> {
    let mut d = Map::new();
    if let Some(path) = req.file() {
        d.insert("rel".into(), json!(labels::request_path(&path, ctx)));
        d.insert("outside".into(), json!(place.outside(&path)));
        d.insert("path".into(), json!(path));
    }
    d
}

/// `details` per kind (contract §1.3).
pub fn details(req: &Request, place: &Place, exists: bool) -> Value {
    let ctx = place.label_ctx();
    let (kind, _) = kind(&req.tool, exists);
    let i = &req.input;
    let mut d = Map::new();
    match kind {
        "shell" => {
            let command = req.text("command").unwrap_or_default();
            let (shown, truncated) = cut(&command, 4096);
            d.insert("command".into(), json!(shown));
            d.insert("cwd".into(), json!(place.cwd));
            d.insert("cwd_rel".into(), json!("."));
            if let Some(description) = req.text("description") {
                d.insert("description".into(), json!(clip(&description, 300)));
            }
            d.insert("lines_total".into(), json!(command.lines().count().max(1)));
            if truncated {
                d.insert("truncated".into(), json!(true));
                d.insert("bytes_total".into(), json!(command.len()));
            }
        }
        "edit" => {
            d = path_details(req, place, &ctx);
            let file = req.file().unwrap_or_default();
            let edits: Vec<(String, String)> = match req.tool.as_str() {
                "MultiEdit" => i["edits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|e| {
                        (
                            e["old_string"].as_str().unwrap_or_default().to_string(),
                            e["new_string"].as_str().unwrap_or_default().to_string(),
                        )
                    })
                    .collect(),
                "NotebookEdit" => vec![(
                    String::new(),
                    i["new_source"].as_str().unwrap_or_default().to_string(),
                )],
                _ => vec![(
                    i["old_string"].as_str().unwrap_or_default().to_string(),
                    i["new_string"].as_str().unwrap_or_default().to_string(),
                )],
            };
            let (mut added, mut removed, mut hunks) = (0, 0, Vec::new());
            for (old, new) in &edits {
                let (h, a, r) = hunk(old, new, start_line(&file, old));
                added += a;
                removed += r;
                hunks.push(h);
            }
            d.insert("added".into(), json!(added));
            d.insert("removed".into(), json!(removed));
            d.insert("hunks".into(), Value::Array(hunks));
            if i["replace_all"] == true {
                d.insert("replace_all".into(), json!(true));
            }
        }
        "write" => {
            d = path_details(req, place, &ctx);
            let content = req.input["content"].as_str().unwrap_or_default();
            let lines: Vec<&str> = content.lines().collect();
            d.insert("exists".into(), json!(exists));
            d.insert("lines_total".into(), json!(lines.len()));
            d.insert(
                "head".into(),
                json!(
                    lines
                        .iter()
                        .take(6)
                        .map(|l| cut(l, 400).0)
                        .collect::<Vec<_>>()
                ),
            );
            if lines.len() > 6 {
                d.insert("truncated".into(), json!(true));
            }
        }
        "read" => {
            d = path_details(req, place, &ctx);
            if let Some(pattern) = req.text("pattern") {
                d.insert("pattern".into(), json!(clip(&pattern, 200)));
            }
            if !d.contains_key("path") {
                d.insert("path".into(), json!(place.cwd));
                d.insert("rel".into(), json!("."));
                d.insert("outside".into(), json!(false));
            }
        }
        "fetch" => {
            let url = req.text("url").unwrap_or_default();
            let scheme = url.split_once(':').map(|(s, _)| s.to_lowercase());
            let (host, path) = labels::url::host_and_path(&url).unwrap_or_default();
            d.insert("url".into(), json!(cut(&url, 2048).0));
            d.insert("scheme".into(), json!(scheme.unwrap_or_default()));
            d.insert("host".into(), json!(host));
            d.insert("path".into(), json!(path));
            d.insert(
                "prompt".into(),
                json!(cut(&req.text("prompt").unwrap_or_default(), 1024).0),
            );
        }
        "search" => {
            d.insert(
                "query".into(),
                json!(cut(&req.text("query").unwrap_or_default(), 1024).0),
            );
            for key in ["allowed_domains", "blocked_domains"] {
                if i[key].is_array() {
                    d.insert(key.into(), small_json(&i[key], 1024));
                }
            }
        }
        "mcp" => {
            let rest = req.tool.strip_prefix("mcp__").unwrap_or(&req.tool);
            let (server, tool) = rest.split_once("__").unwrap_or((rest, ""));
            d.insert("server".into(), json!(server));
            d.insert("tool".into(), json!(tool));
            d.insert("args".into(), small_json(i, 2048));
        }
        "agent" => {
            let name = req
                .text("description")
                .or_else(|| req.text("subagent_type"))
                .unwrap_or_default();
            d.insert("name".into(), json!(clip(&name, 120)));
            d.insert(
                "prompt".into(),
                json!(cut(&req.text("prompt").unwrap_or_default(), 1024).0),
            );
        }
        _ => {
            d.insert("input".into(), small_json(i, 2048));
        }
    }
    Value::Object(d)
}

/// A command that deletes or overwrites.
fn destructive_command(command: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(^|[;&|(\s])(rm\s+-[a-z]*[rf]|rm\s+--(recursive|force)|git\s+push\s+(.*\s)?(-f|--force)\b|git\s+reset\s+--hard|git\s+clean\s+-[a-z]*f|dd\s+|mkfs|shred\s|truncate\s|chmod\s+-R|chown\s+-R)|>\s*/dev/sd|\bdrop\s+(table|database)\b",
        )
        .unwrap()
    });
    RE.is_match(command)
}

/// Verbs of an MCP tool that changes something.
const WRITE_VERBS: [&str; 18] = [
    "create", "update", "add", "post", "send", "delete", "remove", "edit", "set", "merge", "close",
    "assign", "write", "publish", "comment", "reply", "move", "archive",
];
const DELETE_VERBS: [&str; 3] = ["delete", "remove", "archive"];

fn tool_words(tool: &str) -> Vec<String> {
    tool.split(['_', '-'])
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn mark(mark: &str, tone: &str, text: String) -> Value {
    json!({ "mark": mark, "tone": tone, "text": text })
}

/// The marks that make a request high risk (D19).
pub const HIGH_MARKS: [&str; 5] = [
    "outside_project",
    "others_content",
    "network",
    "folder_trust",
    "fresh_clone",
];

fn tone_rank(tone: &str) -> u8 {
    match tone {
        "danger" => 0,
        "caution" => 1,
        _ => 2,
    }
}

/// `{level, marks}` from marks: high when any is one of [`HIGH_MARKS`];
/// marks ordered highest tone first.
pub fn risk(mut marks: Vec<Value>) -> Value {
    marks.sort_by_key(|m| tone_rank(m["tone"].as_str().unwrap_or_default()));
    let high = marks
        .iter()
        .any(|m| HIGH_MARKS.contains(&m["mark"].as_str().unwrap_or_default()));
    json!({ "level": if high { "high" } else { "normal" }, "marks": marks })
}

/// The risk marks of a request (contract §1.4).
pub fn marks(req: &Request, place: &Place, exists: bool, plain: &str) -> Vec<Value> {
    let project = place.project_name();
    let ctx = place.label_ctx();
    let (kind, _) = kind(&req.tool, exists);
    let mut out = Vec::new();
    let outside_text = |path: &str, verb: &str| {
        let rel = labels::request_path(path, &ctx);
        let parts: Vec<&str> = rel.split('/').collect();
        let other = parts
            .iter()
            .find(|p| **p != ".." && **p != "." && !p.is_empty() && **p != "~")
            .map(|p| p.to_string())
            .filter(|_| rel.starts_with(".."))
            .unwrap_or_else(|| {
                Path::new(path)
                    .parent()
                    .map(|p| labels::request_path(&p.to_string_lossy(), &ctx))
                    .unwrap_or_else(|| path.to_string())
            });
        format!("Outside this conversation's folder: it {verb} {other}, not {project}.")
    };
    match kind {
        "shell" => {
            out.push(mark(
                "runs_command",
                "info",
                format!("Runs a command in {project}, on {}.", place.host),
            ));
            let command = req.text("command").unwrap_or_default();
            if destructive_command(&command) {
                out.push(mark(
                    "destructive",
                    "caution",
                    format!("Deletes or overwrites: {}", clip(&command, 80)),
                ));
            }
            // A command Claude Code sees reaching outside the project asks
            // to add that folder.
            let dirs = req
                .suggestions
                .iter()
                .filter(|s| s["type"] == "addDirectories");
            if let Some(dir) = dirs
                .flat_map(|s| s["directories"].as_array().cloned().unwrap_or_default())
                .filter_map(|d| d.as_str().map(str::to_string))
                .find(|d| place.outside(d))
            {
                out.push(mark(
                    "outside_project",
                    "caution",
                    outside_text(&dir, "reaches"),
                ));
            }
        }
        "edit" | "write" | "read" => {
            if let Some(path) = req.file()
                && place.outside(&path)
            {
                let verb = if kind == "read" { "reads" } else { "writes to" };
                out.push(mark(
                    "outside_project",
                    "caution",
                    outside_text(&path, verb),
                ));
            }
            if kind == "write" && exists {
                out.push(mark(
                    "destructive",
                    "caution",
                    format!(
                        "Deletes or overwrites: {}",
                        labels::request_path(&req.file().unwrap_or_default(), &ctx)
                    ),
                ));
            }
        }
        "fetch" => {
            let url = req.text("url").unwrap_or_default();
            let host = labels::url::host_and_path(&url)
                .map(|(h, _)| h)
                .filter(|h| !h.is_empty())
                .unwrap_or_else(|| "a page".into());
            out.push(mark(
                "network",
                "caution",
                format!("Reaches {host} on the internet."),
            ));
        }
        "search" => out.push(mark(
            "network",
            "caution",
            "Searches the web; what it finds reaches Claude.".into(),
        )),
        "mcp" => {
            let tool = req.tool.rsplit("__").next().unwrap_or(&req.tool);
            let words = tool_words(tool);
            let writes = words.iter().any(|w| WRITE_VERBS.contains(&w.as_str()));
            let lower = tool.to_lowercase();
            let others = place
                .others_content
                .iter()
                .any(|p| !p.is_empty() && lower.contains(&p.to_lowercase()));
            let first = plain.chars().next().map(|c| c.to_lowercase().to_string());
            let phrase = first
                .map(|f| format!("{f}{}", &plain[plain.chars().next().unwrap().len_utf8()..]))
                .unwrap_or_default();
            if writes {
                out.push(mark(
                    "shared_change",
                    "caution",
                    format!("Changes something your team sees: {phrase}."),
                ));
                if words.iter().any(|w| DELETE_VERBS.contains(&w.as_str())) {
                    out.push(mark(
                        "destructive",
                        "caution",
                        format!("Deletes or overwrites: {phrase}"),
                    ));
                }
            } else if others {
                out.push(mark(
                    "others_content",
                    "danger",
                    "Reads what other people wrote. Their words reach Claude, and they may try to steer it.".into(),
                ));
            }
        }
        _ => {}
    }
    out
}

/// A copy of an `updatedPermissions` entry for `destination`.
pub fn with_destination(update: &Value, destination: &str) -> Value {
    let mut out = update.clone();
    if let Some(map) = out.as_object_mut() {
        map.insert("destination".into(), json!(destination));
    }
    out
}

/// An entry as compared with another: canonical JSON without its destination.
pub fn canonical(update: &Value) -> String {
    let mut out = update.clone();
    if let Some(map) = out.as_object_mut() {
        map.remove("destination");
    }
    // serde_json's map keeps its keys sorted: one text per value.
    out.to_string()
}

/// A suggestion the session choice may echo.
fn session_kind(s: &Value) -> bool {
    match s["type"].as_str() {
        Some("addRules") => s["behavior"] == "allow" && s["rules"].is_array(),
        Some("setMode") => s["mode"].is_string(),
        Some("addDirectories") => s["directories"].is_array(),
        _ => false,
    }
}

/// A rule as Claude Code writes it: `Bash(npm test *)`, `mcp__tracker__x`.
fn rule_text(rule: &Value) -> String {
    let tool = rule["toolName"].as_str().unwrap_or_default();
    match rule["ruleContent"].as_str().filter(|c| !c.is_empty()) {
        Some(content) => format!("{tool}({content})"),
        None => tool.to_string(),
    }
}

/// What one rule allows, in words.
fn rule_reading(rule: &Value, ctx: &LabelCtx) -> String {
    let tool = rule["toolName"].as_str().unwrap_or_default();
    let content = rule["ruleContent"].as_str().unwrap_or_default().trim();
    if let Some(rest) = tool.strip_prefix("mcp__") {
        let (server, name) = rest.split_once("__").unwrap_or((rest, ""));
        let server = labels::server_name(server);
        return if name.is_empty() {
            format!("every tool of {server}")
        } else {
            format!("every call to {} ({server})", name.replace('_', " "))
        };
    }
    match (tool, content) {
        (_, "") => format!("every {tool} call"),
        ("Bash", "*") => "any command".into(),
        ("Bash", c) => match c.strip_suffix(":*").or_else(|| c.strip_suffix(" *")) {
            Some(prefix) => format!("{}, with any arguments", prefix.trim()),
            None => format!("exactly {c}"),
        },
        ("WebFetch", c) => match c.strip_prefix("domain:") {
            Some(domain) => format!("pages on {domain}"),
            None => format!("WebFetch {c}"),
        },
        ("Read" | "Edit" | "Write" | "Glob" | "Grep", c) => {
            let path = c.trim_start_matches("//").trim_end_matches("/**");
            let path = if c.starts_with("//") {
                format!("/{path}")
            } else {
                path.to_string()
            };
            let verb = match tool {
                "Read" | "Glob" | "Grep" => "reading",
                _ => "editing",
            };
            format!("{verb} {}", labels::request_path(&path, ctx))
        }
        (t, c) => format!("{t} {c}"),
    }
}

/// `(text, plain)` of the entries a choice sends.
pub fn readings(updates: &[Value], ctx: &LabelCtx) -> (String, String) {
    let (mut texts, mut plains) = (Vec::new(), Vec::new());
    for u in updates {
        match u["type"].as_str() {
            Some("addRules") | Some("removeRules") => {
                for rule in u["rules"].as_array().into_iter().flatten() {
                    texts.push(rule_text(rule));
                    plains.push(rule_reading(rule, ctx));
                }
            }
            Some("setMode") => {
                let mode = u["mode"].as_str().unwrap_or_default();
                texts.push(format!("{mode} mode"));
                plains.push(if mode == "acceptEdits" {
                    "Claude Code's “accept edits” mode, until this conversation ends".into()
                } else {
                    format!("Claude Code's {mode} mode, until this conversation ends")
                });
            }
            Some("addDirectories") | Some("removeDirectories") => {
                for dir in u["directories"].as_array().into_iter().flatten() {
                    let dir = dir.as_str().unwrap_or_default();
                    let shown = labels::request_path(dir, ctx);
                    texts.push(shown.clone());
                    plains.push(format!("Adds {shown} to this conversation's folders"));
                }
            }
            _ => {}
        }
    }
    (texts.join(", "), plains.join("; "))
}

/// The choices of a request (contract §1.5), in option order.
pub fn choices(req: &Request, place: &Place) -> Vec<Value> {
    let ctx = place.label_ctx();
    let session: Vec<Value> = req
        .suggestions
        .iter()
        .filter(|s| session_kind(s))
        .map(|s| with_destination(s, "session"))
        .collect();
    let project: Vec<Value> = req
        .suggestions
        .iter()
        .filter(|s| s["type"] == "addRules" && session_kind(s))
        .map(|s| with_destination(s, "localSettings"))
        .collect();
    let rule = |updates: &[Value]| {
        let (text, plain) = readings(updates, &ctx);
        json!({ "text": text, "plain": plain, "update": updates[0], "updates": updates })
    };
    let mut out = vec![json!({ "id": "allow_once", "label": ALLOW_ONCE, "kind": "allow_once" })];
    if !session.is_empty() {
        // The edit mode alone; with a folder or a rule it allows more.
        let edits = session
            .iter()
            .all(|u| u["type"] == "setMode" && u["mode"] == "acceptEdits");
        let label = if edits {
            ALL_EDITS_SESSION
        } else {
            ALWAYS_SESSION
        };
        out.push(json!({ "id": "always_session", "label": label, "kind": "allow_always", "scope": "session", "rule": rule(&session) }));
    }
    if !project.is_empty() {
        out.push(json!({ "id": "always_project", "label": ALWAYS_PROJECT, "kind": "allow_always", "scope": "project", "rule": rule(&project) }));
    }
    out.push(json!({ "id": "deny", "label": DENY, "kind": "deny" }));
    out
}

/// Cuts the object's longest texts until it fits [`MAX_BYTES`].
fn fit(mut perm: Value) -> Value {
    let total = perm.to_string().len();
    if total <= MAX_BYTES {
        return perm;
    }
    for (text_max, list_max) in [(1024usize, 24usize), (256, 8), (80, 3)] {
        if let Some(details) = perm.get_mut("details") {
            shrink(details, text_max, list_max);
            details["truncated"] = json!(true);
            details["bytes_total"] = json!(total);
        }
        if perm.to_string().len() <= MAX_BYTES {
            return perm;
        }
    }
    perm["details"] = json!({ "truncated": true, "bytes_total": total });
    perm
}

fn shrink(value: &mut Value, text_max: usize, list_max: usize) {
    match value {
        Value::String(s) if s.len() > text_max => *s = cut(s, text_max).0,
        Value::Array(items) => {
            items.truncate(list_max);
            items.iter_mut().for_each(|v| shrink(v, text_max, list_max));
        }
        Value::Object(map) => map.values_mut().for_each(|v| shrink(v, text_max, list_max)),
        _ => {}
    }
}

/// Whether a Write's file is there already.
pub fn write_exists(req: &Request) -> bool {
    req.tool == "Write" && req.file().is_some_and(|f| Path::new(&f).exists())
}

/// The `permission` object (contract §1.2).
pub fn object(req: &Request, place: &Place) -> Value {
    let exists = write_exists(req);
    let ctx = place.label_ctx();
    let project = place.project_name();
    let plain = labels::plain(&req.tool, &req.input, &ctx, &project, exists);
    let (kind, kind_label) = kind(&req.tool, exists);
    let choices = choices(req, place);
    let always = if choices.iter().any(|c| c["scope"] == "project") {
        "available"
    } else if choices.iter().any(|c| c["scope"] == "session") {
        "session_only"
    } else {
        "none"
    };
    fit(json!({
        "v": VERSION,
        "kind": kind,
        "kind_label": kind_label,
        "tool": req.tool,
        "plain": plain,
        "details": details(req, place, exists),
        "risk": risk(marks(req, place, exists, &plain)),
        "choices": choices,
        "always": always,
        "subagent": req.subagent.clone().unwrap_or(Value::Null),
        "project": { "folder": place.cwd, "name": project },
        "host": place.host,
        "request_id": req.request_id,
        "tool_use_id": req.tool_use_id,
        "asked_ms": req.asked_ms,
    }))
}

/// Why, in `about.why`: the tool and what it touches.
fn why(perm: &Value) -> String {
    let d = &perm["details"];
    let what = d["command"]
        .as_str()
        .or_else(|| d["rel"].as_str())
        .or_else(|| d["url"].as_str())
        .or_else(|| d["query"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| perm["plain"].as_str().unwrap_or_default().to_string());
    format!(
        "{}: {}",
        perm["tool"].as_str().unwrap_or_default(),
        clip(&what, 200)
    )
}

/// The `harness::ask::open` request for a `permission` object: the generic
/// question (one per choice, same labels) and the object itself.
pub fn card(perm: &Value) -> Value {
    let options: Vec<Value> = perm["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let description = match c["kind"].as_str() {
                Some("allow_once") => "This time only".to_string(),
                Some("deny") => "Claude Code goes on without it".to_string(),
                _ if c["scope"] == "project" => {
                    "Saved in .claude/settings.local.json on this machine".to_string()
                }
                _ => clip(c["rule"]["plain"].as_str().unwrap_or_default(), 300),
            };
            json!({ "label": c["label"], "description": description })
        })
        .collect();
    json!({
        "questions": [{
            "header": "Permission",
            "question": format!("Claude Code asks: {}", perm["plain"].as_str().unwrap_or_default()),
            "multi_select": false,
            "options": options,
        }],
        "about": { "class": "security", "why": why(perm) },
        "permission": perm,
    })
}

/// The person's decision on a permission card.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    AllowOnce,
    /// An Always choice: `scope` is `session` or `project`, `label` the
    /// option chosen, `updates` what the hook sends, `text` the rule's text.
    Always {
        scope: String,
        label: String,
        updates: Vec<Value>,
        text: String,
        plain: String,
    },
    /// A deny, with the person's note when they wrote one.
    Deny {
        message: Option<String>,
    },
    /// The turn ended while the card was open: `stopped` when the person
    /// stopped it.
    Cancelled {
        stopped: bool,
    },
}

impl Decision {
    pub fn allows(&self) -> bool {
        matches!(self, Self::AllowOnce | Self::Always { .. })
    }

    /// `allowed` or `denied`, as a relay's `detail` says it.
    pub fn detail(&self) -> &'static str {
        if self.allows() { "allowed" } else { "denied" }
    }

    /// The option label the person chose, as the relay reports it.
    pub fn choice(&self) -> String {
        match self {
            Self::AllowOnce => ALLOW_ONCE.into(),
            Self::Always { label, .. } => label.clone(),
            Self::Deny { .. } | Self::Cancelled { .. } => DENY.into(),
        }
    }
}

/// The person's decision for the card `request` from its answer (contract
/// §4): the chosen label through `permission.choices`, else the v1 labels;
/// a dismissed card, any other label or words alone deny (the words as the
/// note). An Always label the request no longer offers (a new request after
/// a restart) allows once.
pub fn decide(request: &Value, answer: &Value) -> Decision {
    let note = || {
        let item = answer["answers"].as_array().and_then(|a| a.first());
        let words = item
            .and_then(|i| i["other"].as_str())
            .map(str::trim)
            .unwrap_or_default();
        (!words.is_empty()).then(|| words.to_string())
    };
    if answer["dismissed"] == true {
        return Decision::Deny { message: None };
    }
    let Some(label) = crate::cli::ask::chosen(answer) else {
        // A message that only says allow or deny (an old card's labels).
        let words = note();
        let bare = words.as_deref().map(|w| {
            w.trim_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace())
                .to_lowercase()
        });
        return match bare.as_deref() {
            Some("allow" | "allow once" | "yes") => Decision::AllowOnce,
            Some("deny" | "no") => Decision::Deny { message: None },
            _ => Decision::Deny { message: words },
        };
    };
    let choices = request["permission"]["choices"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let found = choices.iter().find(|c| c["label"] == label);
    match found.map(|c| c["kind"].as_str().unwrap_or_default()) {
        Some("allow_once") => Decision::AllowOnce,
        Some("allow_always") => {
            let c = found.unwrap();
            let updates = c["rule"]["updates"]
                .as_array()
                .cloned()
                .or_else(|| {
                    c["rule"]["update"]
                        .is_object()
                        .then(|| vec![c["rule"]["update"].clone()])
                })
                .unwrap_or_default();
            if updates.is_empty() {
                return Decision::AllowOnce;
            }
            Decision::Always {
                scope: c["scope"].as_str().unwrap_or("session").to_string(),
                label: label.to_string(),
                updates,
                text: c["rule"]["text"].as_str().unwrap_or_default().to_string(),
                plain: c["rule"]["plain"].as_str().unwrap_or_default().to_string(),
            }
        }
        Some("deny") => Decision::Deny { message: note() },
        _ if label == V1_ALLOW || label == ALLOW_ONCE => Decision::AllowOnce,
        _ if [ALWAYS_SESSION, ALL_EDITS_SESSION, ALWAYS_PROJECT].contains(&label) => {
            Decision::AllowOnce
        }
        _ => Decision::Deny { message: note() },
    }
}

/// The hook's answer for `decision` (contract §4). `extra`: entries to send
/// with an allow (a removed conversation rule's `removeRules`, D13).
pub fn hook_output(decision: &Decision, extra: &[Value]) -> Value {
    let decision = match decision {
        Decision::AllowOnce | Decision::Always { .. } => {
            let mut updates = match decision {
                Decision::Always { updates, .. } => updates.clone(),
                _ => Vec::new(),
            };
            updates.extend(extra.iter().cloned());
            if updates.is_empty() {
                json!({ "behavior": "allow" })
            } else {
                json!({ "behavior": "allow", "updatedPermissions": updates })
            }
        }
        Decision::Deny { message } => json!({
            "behavior": "deny",
            "message": message.clone().unwrap_or_else(|| DENIED.into()),
            "interrupt": false,
        }),
        Decision::Cancelled { stopped } => json!({
            "behavior": "deny",
            "message": if *stopped { STOPPED } else { ENDED },
            "interrupt": true,
        }),
    };
    json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } })
}

/// The entries that undo `update` in the session (D13): `removeRules` for
/// rules, `removeDirectories` for folders, the default mode for a mode.
pub fn undo(update: &Value) -> Option<Value> {
    match update["type"].as_str()? {
        "addRules" => Some(json!({
            "type": "removeRules", "rules": update["rules"], "behavior": update["behavior"], "destination": "session",
        })),
        "addDirectories" => Some(json!({
            "type": "removeDirectories", "directories": update["directories"], "destination": "session",
        })),
        "setMode" => {
            Some(json!({ "type": "setMode", "mode": "default", "destination": "session" }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
