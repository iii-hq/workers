//! The label the Chat shows for a Claude Code tool call: what the call does, in
//! the person's words, not the function id ("Reading src/index.mjs", not
//! `claude-code::Read`).
//!
//! The Chat apps show a call's `description` only when the call comes wrapped
//! as the harness writes it, `agent_call { function, description, payload }`,
//! so the worker writes every call that way.
//!
//! `describe_call` must cope with an empty input: while a call streams, its
//! arguments are not parseable yet and the label is the generic one.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::cli::js::{self, clip};

const MAX: usize = 90;

/// What a label needs to know about the conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LabelCtx {
    /// The conversation's folder: a path under it shows relative to it.
    pub cwd: Option<String>,
    /// The person's home: another absolute path under it shows under `~`.
    pub home: Option<String>,
}

static MCP_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("^mcp__({d}+?)__({d}+)$", d = js::DOT)).unwrap());

/// A string field with something in it, trimmed (the JS `str`).
pub(crate) fn text(i: &Value, key: &str) -> Option<String> {
    js::non_blank(i.get(key))
}

/// A string field as written, for a template that uses it untrimmed.
fn raw<'a>(i: &'a Value, key: &str) -> &'a str {
    i.get(key).and_then(Value::as_str).unwrap_or("")
}

/// A path as the person reads it: relative to the conversation's folder, else under `~`.
fn short_path(p: Option<&Value>, ctx: &LabelCtx) -> Option<String> {
    let file = js::non_blank(p)?;
    let mut shown = file.clone();
    if let Some(cwd) = ctx.cwd.as_deref().filter(|c| !c.is_empty())
        && file.starts_with('/')
    {
        let rel = relative(cwd, &file);
        if !rel.is_empty() && !rel.starts_with("..") && !rel.starts_with('/') {
            shown = rel;
        } else if let Some(rest) = ctx
            .home
            .as_deref()
            .filter(|h| !h.is_empty())
            .and_then(|home| file.strip_prefix(home))
            .and_then(|rest| rest.strip_prefix('/'))
        {
            shown = format!("~/{rest}");
        }
    }
    if js::utf16_len(&shown) > 60 {
        let parts: Vec<&str> = shown.split('/').collect();
        shown = format!("…/{}", parts[parts.len().saturating_sub(2)..].join("/"));
    }
    Some(shown)
}

/// Node's `path.resolve` for one path, as its parts: `.`, `..` and repeated slashes gone.
fn resolve(p: &str) -> Vec<String> {
    let mut joined = String::new();
    if !p.starts_with('/') {
        // A relative folder is relative to the worker's, as in Node.
        joined = std::env::current_dir()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default();
        joined.push('/');
    }
    joined.push_str(p);
    let mut parts: Vec<String> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part.to_string()),
        }
    }
    parts
}

/// Node's `path.relative`.
pub(crate) fn relative(from: &str, to: &str) -> String {
    if from == to {
        return String::new();
    }
    let (from, to) = (resolve(from), resolve(to));
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts = vec![".."; from.len() - common];
    parts.extend(to[common..].iter().map(String::as_str));
    parts.join("/")
}

/// Node's `path.basename`: the last part, trailing slashes ignored.
pub(crate) fn basename(p: &str) -> &str {
    let trimmed = p.trim_end_matches('/');
    trimmed.rfind('/').map_or(trimmed, |i| &trimmed[i + 1..])
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn duration(seconds: Option<&Value>) -> String {
    let n = js::number(seconds);
    let s = js::round(if n.is_nan() { 0.0 } else { n });
    if s < 90.0 {
        format!("{} s", js::number_to_string(s))
    } else if s < 5400.0 {
        format!("{} min", js::number_to_string(js::round(s / 60.0)))
    } else {
        format!("{} h", js::number_to_string(js::round(s / 360.0) / 10.0))
    }
}

/// A list in words: `a`, `a and b`, `a, b and c`.
fn and(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// Tool names for a list: `Read, list_files and read_file (Claude Design)`.
fn tool_list(names: &[&str]) -> String {
    let mut plain: Vec<String> = Vec::new();
    let mut by_server: Vec<(String, Vec<String>)> = Vec::new();
    for name in names {
        let Some(m) = MCP_NAME.captures(name) else {
            plain.push(name.to_string());
            continue;
        };
        let server = server_name(&m[1]);
        match by_server.iter_mut().find(|(s, _)| *s == server) {
            Some((_, tools)) => tools.push(m[2].to_string()),
            None => by_server.push((server, vec![m[2].to_string()])),
        }
    }
    let parts: Vec<String> = plain
        .into_iter()
        .chain(
            by_server
                .iter()
                .map(|(server, tools)| format!("{} ({server})", and(tools))),
        )
        .collect();
    and(&parts)
}

static SEPARATORS: LazyLock<Regex> = LazyLock::new(|| Regex::new("[_-]+").unwrap());

/// An MCP server id as a name.
pub(crate) fn server_name(server: &str) -> String {
    match server {
        "claude-artifacts" => "Claude Design".into(),
        "claude_ai_Claude_Docs" => "Claude Docs".into(),
        "linear-server" => "Linear".into(),
        "elevenlabs" => "ElevenLabs".into(),
        _ => SEPARATORS
            .replace_all(server.strip_prefix("claude_ai_").unwrap_or(server), " ")
            .into_owned(),
    }
}

// ---------------------------------------------------------------------------
// Claude Code's own tools

fn in_background(i: &Value, what: String) -> String {
    if js::truthy(i.get("run_in_background")) {
        format!("{what} (in the background)")
    } else {
        what
    }
}

/// The label for one of Claude Code's own tools, None for a tool it does not know.
fn built_in(name: &str, i: &Value, ctx: &LabelCtx) -> Option<String> {
    let label = match name {
        "Bash" => {
            let what = text(i, "description").unwrap_or_else(|| match text(i, "command") {
                Some(_) => format!("Running {}", clip(raw(i, "command"), 70)),
                None => "Running a command".into(),
            });
            in_background(i, what)
        }
        "Read" => read(i, ctx),
        "Write" => format!(
            "Writing {}",
            short_path(i.get("file_path"), ctx).unwrap_or_else(|| "a file".into())
        ),
        "Edit" => {
            let file = short_path(i.get("file_path"), ctx).unwrap_or_else(|| "a file".into());
            if js::truthy(i.get("replace_all")) {
                format!("Editing {file} (all occurrences)")
            } else {
                format!("Editing {file}")
            }
        }
        "MultiEdit" => {
            let n = js::array(i.get("edits")).len();
            let file = short_path(i.get("file_path"), ctx).unwrap_or_else(|| "a file".into());
            if n > 1 {
                format!("Editing {file} ({n} edits)")
            } else {
                format!("Editing {file}")
            }
        }
        "NotebookEdit" => js::trim(&format!(
            "Editing the notebook {}",
            short_path(i.get("notebook_path"), ctx).unwrap_or_default()
        ))
        .to_string(),
        "Glob" => {
            let place = short_path(i.get("path"), ctx);
            match text(i, "pattern") {
                None => "Finding files".into(),
                Some(pattern) => format!("Finding files {}{}", clip(&pattern, 50), within(place)),
            }
        }
        "Grep" => match text(i, "pattern") {
            None => "Searching the code".into(),
            Some(pattern) => {
                let place = short_path(i.get("path"), ctx);
                let kind = text(i, "glob")
                    .or_else(|| text(i, "type").map(|_| format!("*.{}", raw(i, "type"))));
                format!(
                    "Searching for \"{}\"{}{}",
                    clip(&pattern, 50),
                    within(kind),
                    within(place)
                )
            }
        },
        "WebSearch" | "web_search" => match text(i, "query") {
            Some(query) => format!("Searching the web: {}", clip(&query, 70)),
            None => "Searching the web".into(),
        },
        "WebFetch" | "web_fetch" => {
            // `new URL(i.url)`: whatever the field holds, as a string.
            let input = i
                .get("url")
                .map_or_else(|| "undefined".to_string(), js::to_string);
            match url::host_and_path(&input) {
                Some((host, path)) => {
                    let path = if path == "/" { "" } else { &path };
                    format!("Opening {}", clip(&format!("{host}{path}"), 70))
                }
                None => "Opening a page".into(),
            }
        }
        "Agent" | "Task" => {
            let what = match text(i, "description") {
                Some(description) => format!("Sub-agent: {}", clip(&description, 70)),
                None => "Calling a sub-agent".into(),
            };
            in_background(i, what)
        }
        "SendMessage" => send_message(i),
        "ListAgents" => "Listing the agents".into(),
        "Monitor" => text(i, "description").unwrap_or_else(|| match text(i, "command") {
            Some(command) => format!("Watching {}", clip(&command, 60)),
            None => "Watching a process".into(),
        }),
        "TaskStop" => "Stopping a background task".into(),
        "KillShell" => "Stopping a background command".into(),
        "TaskOutput" => "Reading a task's output".into(),
        "BashOutput" => "Reading a command's output".into(),
        "ToolSearch" => tool_search(i),
        "Skill" => match text(i, "skill") {
            Some(_) => format!("Using the skill {}", raw(i, "skill")),
            None => "Using a skill".into(),
        },
        "TodoWrite" => {
            let todos = js::array(i.get("todos"));
            if todos.is_empty() {
                "Updating the to-do list".into()
            } else {
                let done = todos
                    .iter()
                    .filter(|t| t.get("status").and_then(Value::as_str) == Some("completed"))
                    .count();
                format!("Updating the to-do list ({done} of {} done)", todos.len())
            }
        }
        "TaskCreate" => match text(i, "subject") {
            Some(subject) => format!("Creating the task {}", clip(&subject, 60)),
            None => "Creating a task".into(),
        },
        "TaskUpdate" => "Updating a task".into(),
        "TaskList" => "Listing the tasks".into(),
        "TaskGet" => "Reading a task".into(),
        "AskUserQuestion" => {
            let questions = js::array(i.get("questions"));
            match js::non_blank(questions.first().and_then(|q| q.get("question"))) {
                None => "Asking a question".into(),
                Some(first) => {
                    let more = if questions.len() > 1 {
                        format!(
                            " (and {})",
                            plural(questions.len() - 1, "more question", "more questions")
                        )
                    } else {
                        String::new()
                    };
                    format!(
                        "Asking: {}{more}",
                        clip(&first, if more.is_empty() { 75 } else { 50 })
                    )
                }
            }
        }
        "ScheduleWakeup" => {
            if js::truthy(i.get("stop")) {
                "Ending the loop".into()
            } else {
                format!(
                    "Scheduling a wake-up in {}",
                    duration(i.get("delaySeconds"))
                )
            }
        }
        "CronCreate" => match text(i, "cron") {
            Some(_) => format!("Scheduling a task ({})", raw(i, "cron")),
            None => "Scheduling a task".into(),
        },
        "CronDelete" => "Removing a schedule".into(),
        "CronList" => "Listing the schedules".into(),
        "EnterPlanMode" => "Entering plan mode".into(),
        "ExitPlanMode" => "Presenting the plan".into(),
        "EnterWorktree" => match text(i, "name") {
            Some(_) => format!("Entering the worktree {}", raw(i, "name")),
            None => "Entering a worktree".into(),
        },
        "ExitWorktree" => "Leaving the worktree".into(),
        "ListMcpResourcesTool" => match text(i, "server") {
            Some(_) => format!("Listing the resources of {}", server_name(raw(i, "server"))),
            None => "Listing the MCP resources".into(),
        },
        "ReadMcpResourceTool" => match text(i, "uri") {
            Some(uri) => format!("Reading {}", clip(&uri, 70)),
            None => "Reading an MCP resource".into(),
        },
        "PushNotification" => "Sending a notification".into(),
        "SubagentHandback" => "Handing the result back to the main agent".into(),
        "Workflow" => "Running a workflow".into(),
        // The desktop app's artifact tool (the same artifacts as Claude Design).
        "Artifact" => artifact(i),
        _ => return None,
    };
    Some(label)
}

/// ` in <where>` when there is a where.
fn within(place: Option<String>) -> String {
    place.map(|p| format!(" in {p}")).unwrap_or_default()
}

fn read(i: &Value, ctx: &LabelCtx) -> String {
    let Some(file) = short_path(i.get("file_path"), ctx) else {
        return "Reading a file".into();
    };
    if text(i, "pages").is_some() {
        return format!("Reading {file}, pages {}", raw(i, "pages"));
    }
    let (offset, limit) = (js::number(i.get("offset")), js::number(i.get("limit")));
    if offset > 0.0 || limit > 0.0 {
        let from = 1f64.max(if offset.is_nan() || offset == 0.0 {
            1.0
        } else {
            offset
        });
        return if limit > 0.0 {
            let to = from + limit - 1.0;
            format!(
                "Reading {file}, lines {} to {}",
                js::number_to_string(from),
                js::number_to_string(to)
            )
        } else {
            format!("Reading {file} from line {}", js::number_to_string(from))
        };
    }
    format!("Reading {file}")
}

static SUBAGENT_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new("^a[0-9a-f]{12,}$").unwrap());
static SESSION_ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[a-z]+:").unwrap());

fn send_message(i: &Value) -> String {
    let Some(to) = text(i, "to") else {
        return "Sending a message".into();
    };
    // A sub-agent is named by its id (`a` and hex digits): no use to the reader.
    if SUBAGENT_ID.is_match(&to) {
        return "Writing to a sub-agent".into();
    }
    // Another local session, addressed by its socket.
    if SESSION_ADDRESS.is_match(&to) {
        return "Writing to another Claude session".into();
    }
    format!("Writing to {}", clip(&to, 40))
}

fn tool_search(i: &Value) -> String {
    let Some(query) = text(i, "query") else {
        return "Loading tools".into();
    };
    if let Some(list) = query.strip_prefix("select:") {
        let names: Vec<&str> = list
            .split(',')
            .map(js::trim)
            .filter(|n| !n.is_empty())
            .collect();
        let which = if names.len() == 1 {
            "the tool"
        } else {
            "the tools"
        };
        return format!("Loading {which} {}", clip(&tool_list(&names), 70));
    }
    format!(
        "Searching for tools: {}",
        clip(query.strip_prefix('+').unwrap_or(&query), 60)
    )
}

fn artifact(i: &Value) -> String {
    let title = text(i, "title")
        .map(|t| format!(" {}", clip(&t, 60)))
        .unwrap_or_default();
    match i.get("action").and_then(Value::as_str) {
        Some("quickstart") => "Reading the artifacts guide".into(),
        Some("list") => {
            if i.get("scope").and_then(Value::as_str) == Some("files") {
                "Listing the artifact's files".into()
            } else {
                "Listing the artifacts".into()
            }
        }
        Some("read") => match artifact_file(i.get("path")).filter(|f| !f.is_empty()) {
            Some(file) => format!("Reading {file} in the artifact"),
            None => "Reading the artifact".into(),
        },
        // `publish`, and any other action.
        _ => {
            if text(i, "type_url").is_some() && !title.is_empty() {
                format!("Creating the artifact{title}")
            } else if !title.is_empty() {
                format!("Publishing{title}")
            } else if text(i, "file_path").is_some() {
                format!("Publishing {}", basename(raw(i, "file_path")))
            } else {
                "Publishing the artifact".into()
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Claude Design (`claude-artifacts`)

/// A file inside an artifact, without the `project/` every one of them starts with.
fn artifact_file(p: Option<&Value>) -> Option<String> {
    js::non_blank(p).map(|file| file.strip_prefix("project/").unwrap_or(&file).to_string())
}

fn claude_design(tool: &str, i: &Value) -> Option<String> {
    let label = match tool {
        "guide" => format!(
            "Reading the Claude Design guide{}",
            text(i, "intent")
                .map(|_| format!(" ({})", raw(i, "intent")))
                .unwrap_or_default()
        ),
        "list_types" => match text(i, "query") {
            Some(query) => format!("Searching for artifact types: {}", clip(&query, 50)),
            None => "Listing the artifact types".into(),
        },
        "describe_type" => match text(i, "file") {
            Some(_) => format!("Reading the artifact type ({})", basename(raw(i, "file"))),
            None => "Reading the artifact type".into(),
        },
        "list_artifacts" => match text(i, "type") {
            Some(_) => format!("Listing the artifacts ({})", raw(i, "type")),
            None => "Listing the artifacts".into(),
        },
        "get_artifact" => "Opening the artifact".into(),
        "read_artifact" => "Reading the artifact".into(),
        "read_shared_artifact" => match text(i, "artifact_title") {
            Some(title) => format!("Reading the artifact {}", clip(&title, 60)),
            None => "Reading a shared artifact".into(),
        },
        "create_from_type" => match text(i, "title") {
            Some(title) => format!("Creating the artifact {}", clip(&title, 70)),
            None => "Creating an artifact".into(),
        },
        "list_files" => "Listing the artifact's files".into(),
        "read_file" => match artifact_file(i.get("path")).filter(|f| !f.is_empty()) {
            Some(file) => format!("Reading {file} in the artifact"),
            None => "Reading a file in the artifact".into(),
        },
        "edit_version" => {
            let file = artifact_file(i.get("path")).unwrap_or_else(|| "the artifact".into());
            let n = js::array(i.get("edits")).len();
            if n > 1 {
                format!("Editing {file} ({n} edits)")
            } else {
                format!("Editing {file}")
            }
        }
        "publish_files" => match text(i, "label") {
            Some(label) => format!("Publishing: {}", clip(&label, 70)),
            None => match js::array(i.get("files")).len() {
                0 => "Publishing to the artifact".into(),
                n => format!("Publishing {} to the artifact", plural(n, "file", "files")),
            },
        },
        "publish_version" => match text(i, "title") {
            Some(title) => format!("Publishing {}", clip(&title, 70)),
            None => "Publishing a version".into(),
        },
        "upload_asset" => {
            let names: Vec<String> = js::array(i.get("files"))
                .iter()
                .filter_map(|f| js::non_blank(f.get("name")))
                .collect();
            if names.is_empty() {
                "Uploading files to the artifact".into()
            } else {
                format!("Uploading {}", clip(&names.join(", "), 60))
            }
        }
        "read_comments" => "Reading the artifact's comments".into(),
        "reply_comment" | "reply_shared_comment" => "Replying to a comment".into(),
        "resolve_comment" => "Resolving a comment".into(),
        "db_query" => match text(i, "collection") {
            Some(_) => format!("Querying {} in the artifact", raw(i, "collection")),
            None => "Querying the artifact's data".into(),
        },
        "db_list" => match text(i, "collection") {
            Some(_) => format!("Listing {} in the artifact", raw(i, "collection")),
            None => "Listing the artifact's data".into(),
        },
        "db_get" => "Reading the artifact's data".into(),
        "db_write" => match js::array(i.get("ops")).len() {
            0 => "Writing to the artifact's data".into(),
            n => format!(
                "Writing {} to the artifact's data",
                plural(n, "change", "changes")
            ),
        },
        "db_whoami" => "Checking access to the artifact's data".into(),
        "describe_capabilities" => "Reading the artifact's capabilities".into(),
        "declare_capabilities" => "Declaring the artifact's capabilities".into(),
        _ => return None,
    };
    Some(label)
}

// ---------------------------------------------------------------------------
// Other MCP servers: "Server: tool", with the one argument that says which.

const HINT_FIELDS: [&str; 8] = [
    "title", "name", "query", "key", "path", "url", "skill", "uri",
];

fn mcp_label(server: &str, tool: &str, input: &Value) -> String {
    if server == "claude-artifacts" {
        return claude_design(tool, input)
            .unwrap_or_else(|| format!("Claude Design: {}", tool.replace('_', " ")));
    }
    let hint = HINT_FIELDS
        .iter()
        .filter_map(|field| text(input, field))
        .find(|value| js::utf16_len(value) <= 60);
    let base = format!("{}: {}", server_name(server), tool.replace('_', " "));
    match hint {
        Some(hint) => format!("{base} · {}", clip(&hint, 50)),
        None => base,
    }
}

static STRING_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#""([A-Za-z_]+)"{s}*:{s}*("(?:[^"\\]|\\{d})*")"#,
        s = js::SPACE,
        d = js::DOT
    ))
    .unwrap()
});

/// The string fields already whole in a call's arguments while they stream
/// (`{"command":"ls","descr` → `{ command: "ls" }`), so the label can be the
/// specific one before the JSON parses. Good enough for a label: a nested
/// field may show for a moment, until the whole input replaces it.
pub fn partial_fields(json: &str) -> Map<String, Value> {
    let mut out = Map::new();
    for m in STRING_FIELD.captures_iter(json) {
        if out.contains_key(&m[1]) {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<String>(&m[2]) {
            out.insert(m[1].to_string(), Value::String(value));
        }
    }
    out
}

/// The label for a call to Claude Code's tool `name` with `input`, or None to
/// leave the Chat's own fallback (the function id).
pub fn describe_call(name: &str, input: &Value, ctx: &LabelCtx) -> Option<String> {
    let empty = Value::Object(Map::new());
    let args = if input.is_object() { input } else { &empty };
    if let Some(m) = MCP_NAME.captures(name) {
        return Some(clip(&mcp_label(&m[1], &m[2], args), MAX));
    }
    let label = clip(&built_in(name, args, ctx)?, MAX);
    (!label.is_empty()).then_some(label)
}

// ---------------------------------------------------------------------------
// Card text built from tool input

/// Whether `c` reorders or hides text: the bidi controls (U+061C,
/// U+200E–U+200F, U+202A–U+202E, U+2066–U+2069) and every other character
/// Unicode lets a renderer draw as nothing (Default_Ignorable_Code_Point:
/// the soft hyphen, the zero-width characters, the word joiner and the
/// invisible operators, fillers, variation selectors, the tag characters
/// U+E0000–U+E0FFF that can carry hidden ASCII, U+FEFF).
fn hides_text(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFF8}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// Text from a tool's input (or a terminal) as a card or a notice shows it:
/// no C0 or C1 control (a tab reads as a space; a line break is kept only
/// when `multiline`), no bidi control and no zero-width character, so what
/// the person reads is what Claude Code runs.
pub fn sanitize(text: &str, multiline: bool) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\n' if multiline => Some('\n'),
            '\t' => Some(' '),
            c if c.is_control() || hides_text(c) => None,
            c => Some(c),
        })
        .collect()
}

/// [`sanitize`] on every string in `value`.
pub fn sanitize_value(value: &mut Value, multiline: bool) {
    match value {
        Value::String(s) => *s = sanitize(s, multiline),
        Value::Array(items) => items.iter_mut().for_each(|v| sanitize_value(v, multiline)),
        Value::Object(map) => map.values_mut().for_each(|v| sanitize_value(v, multiline)),
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// The plain line of a permission request (permission-requests D19)

/// The most a request's plain line takes.
pub const PLAIN_MAX: usize = 120;

/// A path as a request's plain line names it: relative to the project
/// folder, also when it is beside it (`../acme-api/src/retry.ts`), else
/// under `~`, else as it is.
pub fn request_path(path: &str, ctx: &LabelCtx) -> String {
    let path = path.trim();
    if let Some(cwd) = ctx.cwd.as_deref().filter(|c| !c.is_empty())
        && path.starts_with('/')
    {
        let rel = relative(cwd, path);
        if rel.is_empty() {
            return ".".into();
        }
        let ups = rel.split('/').take_while(|p| *p == "..").count();
        if ups <= 2 && !rel.starts_with('/') {
            return rel;
        }
    }
    if let Some(rest) = ctx
        .home
        .as_deref()
        .filter(|h| !h.is_empty())
        .and_then(|home| path.strip_prefix(home))
        .and_then(|rest| rest.strip_prefix('/'))
    {
        return format!("~/{rest}");
    }
    path.to_string()
}

/// Verbs after which an MCP tool's object reads with "a" ("Create a ticket").
const ONE_THING_VERBS: [&str; 12] = [
    "create", "add", "open", "post", "send", "make", "start", "write", "file", "draft", "book",
    "schedule",
];

/// An MCP tool's name as an imperative phrase: `create_ticket` reads
/// "Create a ticket", `read_all_comments` "Read all comments".
fn tool_phrase(tool: &str) -> String {
    let words: Vec<String> = SEPARATORS
        .split(tool)
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let Some((verb, rest)) = words.split_first() else {
        return tool.to_string();
    };
    let mut out = vec![capitalize(verb)];
    if let Some(next) = rest.first()
        && ONE_THING_VERBS.contains(&verb.as_str())
        && !next.ends_with('s')
        && !["a", "an", "the", "all", "new"].contains(&next.as_str())
    {
        let vowel = next.starts_with(['a', 'e', 'i', 'o', 'u']);
        out.push(if vowel { "an" } else { "a" }.into());
    }
    out.extend(rest.iter().cloned());
    out.join(" ")
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The first line of `text`, with "…" when more lines follow.
fn first_line(text: &str) -> String {
    let mut lines = text.trim().lines();
    let first = lines.next().unwrap_or_default().trim().to_string();
    if lines.next().is_some() {
        format!("{first} …")
    } else {
        first
    }
}

/// The WebSocket a Monitor opens when it runs no command.
pub(crate) fn socket(input: &Value) -> Option<String> {
    text(input.get("ws")?, "url")
}

/// What a permission request asks, as one imperative line (at most
/// [`PLAIN_MAX`] characters): "Run npm test in acme-web", "Edit
/// src/billing.ts", "Create ../acme-api/src/retry.ts", "Fetch
/// docs.acme.dev/webhooks", "Create a ticket in tracker". `project` is the
/// project folder's name; `exists` whether a Write's file is there already.
pub fn plain(tool: &str, input: &Value, ctx: &LabelCtx, project: &str, exists: bool) -> String {
    let empty = Value::Object(Map::new());
    let i = if input.is_object() { input } else { &empty };
    let path = |key: &str| text(i, key).map(|p| request_path(&p, ctx));
    let line = if let Some(m) = MCP_NAME.captures(tool) {
        format!("{} in {}", tool_phrase(&m[2]), server_name(&m[1]))
    } else {
        match tool {
            "Bash" => match text(i, "command") {
                Some(command) => format!("Run {} in {project}", clip(&first_line(&command), 70)),
                None => format!("Run a command in {project}"),
            },
            "Monitor" => match (text(i, "command"), socket(i)) {
                (Some(command), _) => {
                    format!("Watch {} in {project}", clip(&first_line(&command), 70))
                }
                (None, Some(url)) => {
                    let address = match url::host_and_path(&url) {
                        Some((host, path)) if path == "/" => host,
                        Some((host, path)) => format!("{host}{path}"),
                        None => url,
                    };
                    format!("Watch the WebSocket {}", clip(&address, 90))
                }
                (None, None) => format!("Watch a process in {project}"),
            },
            "Edit" | "MultiEdit" => {
                format!(
                    "Edit {}",
                    path("file_path").unwrap_or_else(|| "a file".into())
                )
            }
            "NotebookEdit" => format!(
                "Edit the notebook {}",
                path("notebook_path").unwrap_or_else(|| "a notebook".into())
            ),
            "Write" => {
                let file = path("file_path").unwrap_or_else(|| "a file".into());
                if exists {
                    format!("Overwrite {file}")
                } else {
                    format!("Create {file}")
                }
            }
            "Read" => format!(
                "Read {}",
                path("file_path").unwrap_or_else(|| "a file".into())
            ),
            "Glob" => {
                let place = path("path").unwrap_or_else(|| project.to_string());
                match text(i, "pattern") {
                    Some(pattern) => format!("Find files {} in {place}", clip(&pattern, 50)),
                    None => format!("Find files in {place}"),
                }
            }
            "Grep" => {
                let place = path("path").unwrap_or_else(|| project.to_string());
                match text(i, "pattern") {
                    Some(pattern) => format!("Search for \"{}\" in {place}", clip(&pattern, 50)),
                    None => format!("Search the code in {place}"),
                }
            }
            "WebFetch" | "web_fetch" => {
                let url = i.get("url").map(js::to_string).unwrap_or_default();
                match url::host_and_path(&url) {
                    Some((host, path)) => {
                        let path = if path == "/" { "" } else { &path };
                        format!("Fetch {}", clip(&format!("{host}{path}"), 90))
                    }
                    None => "Fetch a page".into(),
                }
            }
            "WebSearch" | "web_search" => match text(i, "query") {
                Some(query) => format!("Search the web for {}", clip(&query, 80)),
                None => "Search the web".into(),
            },
            "Agent" | "Task" => match text(i, "description") {
                Some(description) => format!("Start the sub-agent {}", clip(&description, 80)),
                None => "Start a sub-agent".into(),
            },
            other => match describe_call(other, i, ctx) {
                Some(label) => label,
                None => format!("Use {other}"),
            },
        }
    };
    clip(&sanitize(&line, false), PLAIN_MAX)
}

/// `new URL(input)`'s `host` and `pathname`, None where the constructor throws.
///
/// The WHATWG parser, for what a label shows: the special schemes with their
/// case, default ports, credentials, backslashes, dot segments and
/// percent-encoding, IPv4 and IPv6 hosts, Punycode, and the other schemes'
/// opaque hosts and paths. Left out: UTS 46's mapping and checks of a
/// non-ASCII host (only lowercase and Punycode here) and the Windows drive
/// letters of `file:` URLs.
pub(crate) mod url {
    use std::fmt::Write;
    use std::net::Ipv6Addr;

    pub(crate) fn host_and_path(input: &str) -> Option<(String, String)> {
        // Leading and trailing controls and spaces go, and tabs and newlines anywhere.
        let input: String = input
            .trim_matches(|c: char| c <= ' ')
            .chars()
            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect();
        let (scheme, rest) = input.split_once(':')?;
        let mut chars = scheme.chars();
        let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if !valid {
            return None;
        }
        match scheme.to_ascii_lowercase().as_str() {
            "file" => file(rest),
            "http" | "ws" => special(rest, 80),
            "https" | "wss" => special(rest, 443),
            "ftp" => special(rest, 21),
            _ => not_special(rest),
        }
    }

    fn special(rest: &str, default_port: u16) -> Option<(String, String)> {
        let rest = rest.trim_start_matches(['/', '\\']);
        let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
        let (authority, after) = rest.split_at(end);
        let (host, port_text) = split_port(after_credentials(authority))?;
        let mut host = special_host(host)?;
        if let Some(port) = port(port_text)?
            && port != default_port
        {
            host = format!("{host}:{port}");
        }
        Some((host, path(after, true)))
    }

    fn not_special(rest: &str) -> Option<(String, String)> {
        if let Some(rest) = rest.strip_prefix("//") {
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let (authority, after) = rest.split_at(end);
            let host_port = after_credentials(authority);
            if host_port.is_empty() && authority.contains('@') {
                return None;
            }
            let (host, port_text) = split_port(host_port)?;
            let mut host = opaque_host(host)?;
            if let Some(port) = port(port_text)? {
                host = format!("{host}:{port}");
            }
            let path = if after.starts_with('/') {
                path(after, false)
            } else {
                String::new()
            };
            return Some((host, path));
        }
        if rest.starts_with('/') {
            return Some((String::new(), path(rest, false)));
        }
        // An opaque path (`mailto:`, `data:`): as written, controls escaped.
        let end = rest.find(['?', '#']).unwrap_or(rest.len());
        Some((String::new(), encode(&rest[..end], in_c0_set)))
    }

    fn file(rest: &str) -> Option<(String, String)> {
        let is_separator = |c: char| c == '/' || c == '\\';
        let mut chars = rest.chars();
        if !(chars.next().is_some_and(is_separator) && chars.next().is_some_and(is_separator)) {
            return Some((String::new(), path(rest, true)));
        }
        let rest = &rest[2..];
        let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
        let (host, after) = rest.split_at(end);
        let host = match host {
            "" => String::new(),
            _ => Some(special_host(host)?)
                .filter(|h| h != "localhost")
                .unwrap_or_default(),
        };
        Some((host, path(after, true)))
    }

    /// The host and port, after any `user:password@`.
    fn after_credentials(authority: &str) -> &str {
        authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host)
    }

    /// The host and the port text after the first `:` outside brackets; None for a port without a host.
    fn split_port(s: &str) -> Option<(&str, Option<&str>)> {
        let mut in_brackets = false;
        for (i, c) in s.char_indices() {
            match c {
                '[' => in_brackets = true,
                ']' => in_brackets = false,
                ':' if !in_brackets => return (i > 0).then(|| (&s[..i], Some(&s[i + 1..]))),
                _ => {}
            }
        }
        Some((s, None))
    }

    /// The port, None inside for none; None outside where the parser fails.
    fn port(text: Option<&str>) -> Option<Option<u16>> {
        let Some(text) = text.filter(|t| !t.is_empty()) else {
            return Some(None);
        };
        let port = text.chars().try_fold(0u32, |n, c| {
            let n = n * 10 + c.to_digit(10)?;
            (n <= 65535).then_some(n)
        })?;
        Some(Some(port as u16))
    }

    fn special_host(s: &str) -> Option<String> {
        if let Some(inner) = s.strip_prefix('[') {
            return ipv6(inner.strip_suffix(']')?).map(|h| format!("[{h}]"));
        }
        let decoded = String::from_utf8_lossy(&percent_decode(s)).into_owned();
        let ascii = decoded
            .split('.')
            .map(|label| {
                let label = label.to_lowercase();
                if label.is_ascii() {
                    Some(label)
                } else if label.contains('\u{FFFD}') {
                    None
                } else {
                    punycode(&label).map(|p| format!("xn--{p}"))
                }
            })
            .collect::<Option<Vec<_>>>()?
            .join(".");
        if ascii.is_empty() || ascii.chars().any(forbidden_in_domain) {
            return None;
        }
        if ends_in_number(&ascii) {
            return ipv4(&ascii);
        }
        Some(ascii)
    }

    fn opaque_host(s: &str) -> Option<String> {
        if let Some(inner) = s.strip_prefix('[') {
            return ipv6(inner.strip_suffix(']')?).map(|h| format!("[{h}]"));
        }
        let forbidden = |c: char| {
            matches!(
                c,
                '\0' | '\t'
                    | '\n'
                    | '\r'
                    | ' '
                    | '#'
                    | '/'
                    | ':'
                    | '<'
                    | '>'
                    | '?'
                    | '@'
                    | '['
                    | '\\'
                    | ']'
                    | '^'
                    | '|'
            )
        };
        if s.chars().any(forbidden) {
            return None;
        }
        Some(encode(s, in_c0_set))
    }

    fn forbidden_in_domain(c: char) -> bool {
        c <= '\u{1F}'
            || matches!(
                c,
                ' ' | '#'
                    | '%'
                    | '/'
                    | ':'
                    | '<'
                    | '>'
                    | '?'
                    | '@'
                    | '['
                    | '\\'
                    | ']'
                    | '^'
                    | '|'
                    | '\u{7F}'
            )
    }

    fn ends_in_number(host: &str) -> bool {
        let mut parts: Vec<&str> = host.split('.').collect();
        if parts.last() == Some(&"") {
            if parts.len() == 1 {
                return false;
            }
            parts.pop();
        }
        let last = parts[parts.len() - 1];
        (!last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()))
            || ipv4_number(last).is_some()
    }

    /// One part of an IPv4 host: decimal, `0x` hex or `0` octal.
    fn ipv4_number(s: &str) -> Option<u64> {
        if s.is_empty() {
            return None;
        }
        let (digits, radix) =
            if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                (hex, 16)
            } else if s.len() > 1 && s.starts_with('0') {
                (&s[1..], 8)
            } else {
                (s, 10)
            };
        digits.chars().try_fold(0u64, |n, c| {
            Some(
                n.saturating_mul(u64::from(radix))
                    .saturating_add(u64::from(c.to_digit(radix)?)),
            )
        })
    }

    fn ipv4(host: &str) -> Option<String> {
        let mut parts: Vec<&str> = host.split('.').collect();
        if parts.len() > 1 && parts.last() == Some(&"") {
            parts.pop();
        }
        if parts.len() > 4 {
            return None;
        }
        let numbers = parts
            .iter()
            .map(|p| ipv4_number(p))
            .collect::<Option<Vec<u64>>>()?;
        let (last, init) = numbers.split_last()?;
        if init.iter().any(|&n| n > 255) || *last >= 256u64.pow(5 - numbers.len() as u32) {
            return None;
        }
        let address = init
            .iter()
            .enumerate()
            .fold(*last, |sum, (i, &n)| sum + n * 256u64.pow(3 - i as u32));
        Some(format!(
            "{}.{}.{}.{}",
            address >> 24,
            (address >> 16) & 255,
            (address >> 8) & 255,
            address & 255
        ))
    }

    /// An IPv6 host as WHATWG writes it: lowercase hex, the first longest run of zeros as `::`.
    fn ipv6(inner: &str) -> Option<String> {
        let pieces = inner.parse::<Ipv6Addr>().ok()?.segments();
        let mut compress: Option<(usize, usize)> = None;
        let mut i = 0;
        while i < 8 {
            if pieces[i] != 0 {
                i += 1;
                continue;
            }
            let start = i;
            while i < 8 && pieces[i] == 0 {
                i += 1;
            }
            if i - start > 1 && compress.is_none_or(|(_, len)| i - start > len) {
                compress = Some((start, i - start));
            }
        }
        let mut out = String::new();
        let mut i = 0;
        while i < 8 {
            if let Some((_, len)) = compress.filter(|&(start, _)| start == i) {
                out.push_str(if i == 0 { "::" } else { ":" });
                i += len;
                continue;
            }
            let _ = write!(out, "{:x}", pieces[i]);
            if i != 7 {
                out.push(':');
            }
            i += 1;
        }
        Some(out)
    }

    fn percent_decode(s: &str) -> Vec<u8> {
        let bytes = s.as_bytes();
        let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16));
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%'
                && let (Some(high), Some(low)) = (hex(bytes.get(i + 1)), hex(bytes.get(i + 2)))
            {
                out.push((high * 16 + low) as u8);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        }
        out
    }

    fn in_c0_set(c: char) -> bool {
        !(' '..='~').contains(&c)
    }

    /// The path percent-encode set, `^` included as in Node 24.
    fn in_path_set(c: char) -> bool {
        in_c0_set(c) || matches!(c, ' ' | '"' | '#' | '<' | '>' | '?' | '^' | '`' | '{' | '}')
    }

    fn encode(s: &str, in_set: fn(char) -> bool) -> String {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            if in_set(c) {
                for b in c.encode_utf8(&mut [0; 4]).bytes() {
                    let _ = write!(out, "%{b:02X}");
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    /// The `pathname` for what follows the host: up to the query or fragment, dot segments resolved.
    fn path(after: &str, special: bool) -> String {
        let is_separator = |c: char| c == '/' || (special && c == '\\');
        let end = after.find(['?', '#']).unwrap_or(after.len());
        let body = &after[..end];
        let body = body.strip_prefix(is_separator).unwrap_or(body);
        let segments: Vec<&str> = body.split(is_separator).collect();
        let mut out: Vec<String> = Vec::new();
        for (i, segment) in segments.iter().enumerate() {
            let last = i + 1 == segments.len();
            let lower = segment.to_ascii_lowercase();
            if matches!(lower.as_str(), ".." | ".%2e" | "%2e." | "%2e%2e") {
                out.pop();
                if last {
                    out.push(String::new());
                }
            } else if matches!(lower.as_str(), "." | "%2e") {
                if last {
                    out.push(String::new());
                }
            } else {
                out.push(encode(segment, in_path_set));
            }
        }
        format!("/{}", out.join("/"))
    }

    /// RFC 3492's Punycode for one label.
    fn punycode(label: &str) -> Option<String> {
        const BASE: u32 = 36;
        const T_MIN: u32 = 1;
        const T_MAX: u32 = 26;
        let adapt = |delta: u32, points: u32, first: bool| {
            let mut delta = if first { delta / 700 } else { delta / 2 };
            delta += delta / points;
            let mut k = 0;
            while delta > ((BASE - T_MIN) * T_MAX) / 2 {
                delta /= BASE - T_MIN;
                k += BASE;
            }
            k + (BASE - T_MIN + 1) * delta / (delta + 38)
        };
        let digit = |d: u32| {
            char::from(if d < 26 {
                b'a' + d as u8
            } else {
                b'0' + (d - 26) as u8
            })
        };
        let points: Vec<u32> = label.chars().map(u32::from).collect();
        let mut out: String = label.chars().filter(char::is_ascii).collect();
        let basic = out.len() as u32;
        let mut handled = basic;
        if basic > 0 {
            out.push('-');
        }
        let (mut n, mut delta, mut bias) = (128u32, 0u32, 72u32);
        while (handled as usize) < points.len() {
            let m = points.iter().copied().filter(|&p| p >= n).min()?;
            delta = delta.checked_add((m - n).checked_mul(handled + 1)?)?;
            n = m;
            for &p in &points {
                if p < n {
                    delta = delta.checked_add(1)?;
                }
                if p == n {
                    let mut q = delta;
                    let mut k = BASE;
                    loop {
                        let t = if k <= bias {
                            T_MIN
                        } else if k >= bias + T_MAX {
                            T_MAX
                        } else {
                            k - bias
                        };
                        if q < t {
                            break;
                        }
                        out.push(digit(t + (q - t) % (BASE - t)));
                        q = (q - t) / (BASE - t);
                        k += BASE;
                    }
                    out.push(digit(q));
                    bias = adapt(delta, handled + 1, handled == basic);
                    delta = 0;
                    handled += 1;
                }
            }
            delta += 1;
            n += 1;
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ctx() -> LabelCtx {
        LabelCtx {
            cwd: Some("/home/u/proj".into()),
            home: Some("/home/u".into()),
        }
    }

    /// Every built-in tool, the MCP shapes, paths, URLs and clipping, with the
    /// labels `labels.mjs` gave for the same input and context.
    #[rustfmt::skip]
    const CASES: &[(&str, &str, Option<&str>)] = &[
        ("Bash", r#"{}"#, Some("Running a command")),
        ("Bash", r#"{"command":"ls -la"}"#, Some("Running ls -la")),
        ("Bash", r#"{"command":"  git   status\n --short ","run_in_background":true}"#, Some("Running git status --short (in the background)")),
        ("Bash", r#"{"description":" List files ","command":"ls"}"#, Some("List files")),
        ("Bash", r#"{"command":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#, Some("Running aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa…")),
        ("Bash", r#"{"description":"   ","command":"pwd"}"#, Some("Running pwd")),
        ("Read", r#"{}"#, Some("Reading a file")),
        ("Read", r#"{"file_path":"/home/u/proj/src/main.rs"}"#, Some("Reading src/main.rs")),
        ("Read", r#"{"file_path":"/home/u/other/x.txt"}"#, Some("Reading ~/other/x.txt")),
        ("Read", r#"{"file_path":"/etc/hosts"}"#, Some("Reading /etc/hosts")),
        ("Read", r#"{"file_path":"relative/file.md"}"#, Some("Reading relative/file.md")),
        ("Read", r#"{"file_path":"/home/u/proj"}"#, Some("Reading ~/proj")),
        ("Read", r#"{"file_path":"/home/u/proj/../proj/a/./b.rs"}"#, Some("Reading a/b.rs")),
        ("Read", r#"{"file_path":"/home/u/proj/..cache/x"}"#, Some("Reading ~/proj/..cache/x")),
        ("Read", r#"{"file_path":"/home/u/proj/dddddddddddddddddddddddddddddd/eeeeeeeeeeeeeeeeeeeeeeeeeeeeee/file.rs"}"#, Some("Reading …/eeeeeeeeeeeeeeeeeeeeeeeeeeeeee/file.rs")),
        ("Read", r#"{"file_path":"/home/u/proj/a.pdf","pages":" 1-5 "}"#, Some("Reading a.pdf, pages 1-5")),
        ("Read", r#"{"file_path":"/home/u/proj/a.rs","offset":10,"limit":20}"#, Some("Reading a.rs, lines 10 to 29")),
        ("Read", r#"{"file_path":"/home/u/proj/a.rs","offset":10}"#, Some("Reading a.rs from line 10")),
        ("Read", r#"{"file_path":"/home/u/proj/a.rs","limit":5}"#, Some("Reading a.rs, lines 1 to 5")),
        ("Read", r#"{"file_path":"/home/u/proj/a.rs","offset":"7","limit":"3"}"#, Some("Reading a.rs, lines 7 to 9")),
        ("Read", r#"{"file_path":"/home/u/proj/a.rs","offset":2.5,"limit":1}"#, Some("Reading a.rs, lines 2.5 to 2.5")),
        ("Read", r#"{"file_path":"/home/u/proj/a.rs","offset":-4,"limit":0}"#, Some("Reading a.rs")),
        ("Read", r#"{"file_path":"/home/u/proj/a.rs","offset":0,"limit":"Infinity"}"#, Some("Reading a.rs, lines 1 to Infinity")),
        ("Write", r#"{}"#, Some("Writing a file")),
        ("Write", r#"{"file_path":"/home/u/proj/out.txt"}"#, Some("Writing out.txt")),
        ("Edit", r#"{"file_path":"/home/u/proj/a.rs"}"#, Some("Editing a.rs")),
        ("Edit", r#"{"file_path":"/home/u/proj/a.rs","replace_all":true}"#, Some("Editing a.rs (all occurrences)")),
        ("Edit", r#"{"replace_all":1}"#, Some("Editing a file (all occurrences)")),
        ("MultiEdit", r#"{"file_path":"/home/u/proj/a.rs","edits":[{},{},{}]}"#, Some("Editing a.rs (3 edits)")),
        ("MultiEdit", r#"{"file_path":"/home/u/proj/a.rs","edits":[{}]}"#, Some("Editing a.rs")),
        ("MultiEdit", r#"{}"#, Some("Editing a file")),
        ("NotebookEdit", r#"{}"#, Some("Editing the notebook")),
        ("NotebookEdit", r#"{"notebook_path":"/home/u/proj/n.ipynb"}"#, Some("Editing the notebook n.ipynb")),
        ("Glob", r#"{}"#, Some("Finding files")),
        ("Glob", r#"{"pattern":"**/*.rs"}"#, Some("Finding files **/*.rs")),
        ("Glob", r#"{"pattern":"**/*.rs","path":"/home/u/proj/src"}"#, Some("Finding files **/*.rs in src")),
        ("Glob", r#"{"path":"/home/u/proj/src"}"#, Some("Finding files")),
        ("Grep", r#"{}"#, Some("Searching the code")),
        ("Grep", r#"{"pattern":"fn main"}"#, Some("Searching for \"fn main\"")),
        ("Grep", r#"{"pattern":"TODO","glob":"*.ts","path":"/home/u/proj/web"}"#, Some("Searching for \"TODO\" in *.ts in web")),
        ("Grep", r#"{"pattern":"x","type":" rs "}"#, Some("Searching for \"x\" in *. rs")),
        ("Grep", r#"{"pattern":"pppppppppppppppppppppppppppppppppppppppppppppppppppppppppppp"}"#, Some("Searching for \"ppppppppppppppppppppppppppppppppppppppppppppppppp…\"")),
        ("WebSearch", r#"{}"#, Some("Searching the web")),
        ("WebSearch", r#"{"query":"rust tokio timeout"}"#, Some("Searching the web: rust tokio timeout")),
        ("web_search", r#"{"query":"x"}"#, Some("Searching the web: x")),
        ("WebFetch", r#"{}"#, Some("Opening a page")),
        ("WebFetch", r#"{"url":"https://example.com"}"#, Some("Opening example.com")),
        ("WebFetch", r#"{"url":"https://Example.COM/a b/\"x\"<y>`z`{w}^v|u"}"#, Some("Opening example.com/a%20b/%22x%22%3Cy%3E%60z%60%7Bw%7D%5Ev|u")),
        ("WebFetch", r#"{"url":"https://ex%41mple.com:443/x"}"#, Some("Opening example.com/x")),
        ("WebFetch", r#"{"url":"http://user:pw@h.com:8080/p?q#f"}"#, Some("Opening h.com:8080/p")),
        ("WebFetch", r#"{"url":"http:example.com/x"}"#, Some("Opening example.com/x")),
        ("WebFetch", r#"{"url":"https:\\\\h.com\\a\\b"}"#, Some("Opening h.com/a/b")),
        ("WebFetch", r#"{"url":"http://h.com/a/./b/../c/%2e%2E/d"}"#, Some("Opening h.com/a/d")),
        ("WebFetch", r#"{"url":"http://h.com/a/.."}"#, Some("Opening h.com")),
        ("WebFetch", r#"{"url":"http://127.1/"}"#, Some("Opening 127.0.0.1")),
        ("WebFetch", r#"{"url":"http://0x7f.0.0.1/x"}"#, Some("Opening 127.0.0.1/x")),
        ("WebFetch", r#"{"url":"http://1.2.3.4.5/"}"#, Some("Opening a page")),
        ("WebFetch", r#"{"url":"http://[0:0::1]:81/x"}"#, Some("Opening [::1]:81/x")),
        ("WebFetch", r#"{"url":"https://ação.com/ç"}"#, Some("Opening xn--ao-siap.com/%C3%A7")),
        ("WebFetch", r#"{"url":"https://Bücher.example/"}"#, Some("Opening xn--bcher-kva.example")),
        ("WebFetch", r#"{"url":"file:///etc/passwd"}"#, Some("Opening /etc/passwd")),
        ("WebFetch", r#"{"url":"file://server/share"}"#, Some("Opening server/share")),
        ("WebFetch", r#"{"url":"mailto:a@b.com"}"#, Some("Opening a@b.com")),
        ("WebFetch", r#"{"url":"not a url"}"#, Some("Opening a page")),
        ("WebFetch", r#"{"url":"https://"}"#, Some("Opening a page")),
        ("WebFetch", r#"{"url":"https://h.com:99999/"}"#, Some("Opening a page")),
        ("WebFetch", r#"{"url":"https://h.com:12a/"}"#, Some("Opening a page")),
        ("WebFetch", r#"{"url":"  https://h.com/\tx\n "}"#, Some("Opening h.com/x")),
        ("WebFetch", r#"{"url":"chrome://settings/a"}"#, Some("Opening settings/a")),
        ("WebFetch", r#"{"url":"data:text/plain,hi there"}"#, Some("Opening text/plain,hi there")),
        ("WebFetch", r#"{"url":"https://h.com?x"}"#, Some("Opening h.com")),
        ("WebFetch", r#"{"url":"https://exa mple.com/"}"#, Some("Opening a page")),
        ("WebFetch", r#"{"url":"https://h.com/é"}"#, Some("Opening h.com/%C3%A9")),
        ("WebFetch", r#"{"url":"ws://h:80/"}"#, Some("Opening h")),
        ("WebFetch", r#"{"url":"https://h.com./a"}"#, Some("Opening h.com./a")),
        ("WebFetch", r#"{"url":"https://docs.rs/tokio/latest/tokio/process/struct.Command.html#method.kill_on_drop"}"#, Some("Opening docs.rs/tokio/latest/tokio/process/struct.Command.html")),
        ("WebFetch", r#"{"url":"https://example.com/qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq"}"#, Some("Opening example.com/qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq…")),
        ("WebFetch", r#"{"url":["https://a.com/x"]}"#, Some("Opening a.com/x")),
        ("WebFetch", r#"{"url":5}"#, Some("Opening a page")),
        ("web_fetch", r#"{"url":"https://a.com/b"}"#, Some("Opening a.com/b")),
        ("WebFetch", r#"{"url":"http://[::ffff:1.2.3.4]/"}"#, Some("Opening [::ffff:102:304]")),
        ("WebFetch", r#"{"url":"http://[1:0:0:2:0:0:0:3]/"}"#, Some("Opening [1:0:0:2::3]")),
        ("WebFetch", r#"{"url":"http://h.com:/x"}"#, Some("Opening h.com/x")),
        ("WebFetch", r#"{"url":"http://@h.com/"}"#, Some("Opening h.com")),
        ("WebFetch", r#"{"url":"http://a@/"}"#, Some("Opening a page")),
        ("WebFetch", r#"{"url":"foo://h:8/x"}"#, Some("Opening h:8/x")),
        ("WebFetch", r#"{"url":"foo://h"}"#, Some("Opening h")),
        ("WebFetch", r#"{"url":"foo:/a/../b"}"#, Some("Opening /b")),
        ("WebFetch", r#"{"url":"file://localhost/x"}"#, Some("Opening /x")),
        ("WebFetch", r#"{"url":"http://09.1/"}"#, Some("Opening a page")),
        ("WebFetch", r#"{"url":"http://0x/"}"#, Some("Opening 0.0.0.0")),
        ("WebFetch", r#"{"url":"http://256.256/"}"#, Some("Opening a page")),
        ("WebFetch", r#"{"url":"http://1.2.3.256/"}"#, Some("Opening a page")),
        ("Agent", r#"{}"#, Some("Calling a sub-agent")),
        ("Agent", r#"{"description":"Review the diff"}"#, Some("Sub-agent: Review the diff")),
        ("Agent", r#"{"description":"Review","run_in_background":true}"#, Some("Sub-agent: Review (in the background)")),
        ("Task", r#"{"description":"Old"}"#, Some("Sub-agent: Old")),
        ("SendMessage", r#"{}"#, Some("Sending a message")),
        ("SendMessage", r#"{"to":"a0123456789abcdef"}"#, Some("Writing to a sub-agent")),
        ("SendMessage", r#"{"to":"a0123"}"#, Some("Writing to a0123")),
        ("SendMessage", r#"{"to":"unix:/tmp/x.sock"}"#, Some("Writing to another Claude session")),
        ("SendMessage", r#"{"to":"reviewer"}"#, Some("Writing to reviewer")),
        ("SendMessage", r#"{"to":"nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn"}"#, Some("Writing to nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn…")),
        ("ListAgents", r#"{}"#, Some("Listing the agents")),
        ("Monitor", r#"{}"#, Some("Watching a process")),
        ("Monitor", r#"{"command":"tail -f log"}"#, Some("Watching tail -f log")),
        ("Monitor", r#"{"description":"Waiting for CI"}"#, Some("Waiting for CI")),
        ("TaskStop", r#"{}"#, Some("Stopping a background task")),
        ("KillShell", r#"{}"#, Some("Stopping a background command")),
        ("TaskOutput", r#"{}"#, Some("Reading a task's output")),
        ("BashOutput", r#"{}"#, Some("Reading a command's output")),
        ("ToolSearch", r#"{}"#, Some("Loading tools")),
        ("ToolSearch", r#"{"query":"select:Read"}"#, Some("Loading the tool Read")),
        ("ToolSearch", r#"{"query":"select:Read,Edit,Grep"}"#, Some("Loading the tools Read, Edit and Grep")),
        ("ToolSearch", r#"{"query":"select:mcp__claude-artifacts__list_files,mcp__claude-artifacts__read_file,Read"}"#, Some("Loading the tools Read and list_files and read_file (Claude Design)")),
        ("ToolSearch", r#"{"query":"select:mcp__notes__read_item,mcp__linear-server__get_issue"}"#, Some("Loading the tools read_item (notes) and get_issue (Linear)")),
        ("ToolSearch", r#"{"query":"select:"}"#, Some("Loading the tools")),
        ("ToolSearch", r#"{"query":"+slack send"}"#, Some("Searching for tools: slack send")),
        ("ToolSearch", r#"{"query":"notebook jupyter"}"#, Some("Searching for tools: notebook jupyter")),
        ("Skill", r#"{}"#, Some("Using a skill")),
        ("Skill", r#"{"skill":"verify"}"#, Some("Using the skill verify")),
        ("TodoWrite", r#"{}"#, Some("Updating the to-do list")),
        ("TodoWrite", r#"{"todos":[{"status":"completed"},{"status":"pending"},null,{"status":"completed"}]}"#, Some("Updating the to-do list (2 of 4 done)")),
        ("TaskCreate", r#"{}"#, Some("Creating a task")),
        ("TaskCreate", r#"{"subject":"Port the modules"}"#, Some("Creating the task Port the modules")),
        ("TaskUpdate", r#"{}"#, Some("Updating a task")),
        ("TaskList", r#"{}"#, Some("Listing the tasks")),
        ("TaskGet", r#"{}"#, Some("Reading a task")),
        ("AskUserQuestion", r#"{}"#, Some("Asking a question")),
        ("AskUserQuestion", r#"{"questions":[{"question":"Which path?"}]}"#, Some("Asking: Which path?")),
        ("AskUserQuestion", r#"{"questions":[{"question":"Which path?"},{}]}"#, Some("Asking: Which path? (and 1 more question)")),
        ("AskUserQuestion", r#"{"questions":[{"question":"Q"},{},{}]}"#, Some("Asking: Q (and 2 more questions)")),
        ("AskUserQuestion", r#"{"questions":[{"question":"wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww"}]}"#, Some("Asking: wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww…")),
        ("AskUserQuestion", r#"{"questions":[{"question":"wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww"},{}]}"#, Some("Asking: wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww… (and 1 more question)")),
        ("ScheduleWakeup", r#"{}"#, Some("Scheduling a wake-up in 0 s")),
        ("ScheduleWakeup", r#"{"stop":true}"#, Some("Ending the loop")),
        ("ScheduleWakeup", r#"{"delaySeconds":45}"#, Some("Scheduling a wake-up in 45 s")),
        ("ScheduleWakeup", r#"{"delaySeconds":89.6}"#, Some("Scheduling a wake-up in 2 min")),
        ("ScheduleWakeup", r#"{"delaySeconds":600}"#, Some("Scheduling a wake-up in 10 min")),
        ("ScheduleWakeup", r#"{"delaySeconds":5399}"#, Some("Scheduling a wake-up in 90 min")),
        ("ScheduleWakeup", r#"{"delaySeconds":5400}"#, Some("Scheduling a wake-up in 1.5 h")),
        ("ScheduleWakeup", r#"{"delaySeconds":7200}"#, Some("Scheduling a wake-up in 2 h")),
        ("ScheduleWakeup", r#"{"delaySeconds":"120"}"#, Some("Scheduling a wake-up in 2 min")),
        ("ScheduleWakeup", r#"{"delaySeconds":1e+22}"#, Some("Scheduling a wake-up in 2777777777777777700 h")),
        ("CronCreate", r#"{}"#, Some("Scheduling a task")),
        ("CronCreate", r#"{"cron":"*/5 * * * *"}"#, Some("Scheduling a task (*/5 * * * *)")),
        ("CronDelete", r#"{}"#, Some("Removing a schedule")),
        ("CronList", r#"{}"#, Some("Listing the schedules")),
        ("EnterPlanMode", r#"{}"#, Some("Entering plan mode")),
        ("ExitPlanMode", r#"{}"#, Some("Presenting the plan")),
        ("EnterWorktree", r#"{}"#, Some("Entering a worktree")),
        ("EnterWorktree", r#"{"name":"feat-x"}"#, Some("Entering the worktree feat-x")),
        ("ExitWorktree", r#"{}"#, Some("Leaving the worktree")),
        ("ListMcpResourcesTool", r#"{}"#, Some("Listing the MCP resources")),
        ("ListMcpResourcesTool", r#"{"server":"linear-server"}"#, Some("Listing the resources of Linear")),
        ("ListMcpResourcesTool", r#"{"server":"claude_ai_Google_Drive"}"#, Some("Listing the resources of Google Drive")),
        ("ListMcpResourcesTool", r#"{"server":" notes "}"#, Some("Listing the resources of notes")),
        ("ReadMcpResourceTool", r#"{}"#, Some("Reading an MCP resource")),
        ("ReadMcpResourceTool", r#"{"uri":"notes://items/42"}"#, Some("Reading notes://items/42")),
        ("PushNotification", r#"{}"#, Some("Sending a notification")),
        ("SubagentHandback", r#"{}"#, Some("Handing the result back to the main agent")),
        ("Workflow", r#"{}"#, Some("Running a workflow")),
        ("Artifact", r#"{}"#, Some("Publishing the artifact")),
        ("Artifact", r#"{"action":"quickstart"}"#, Some("Reading the artifacts guide")),
        ("Artifact", r#"{"action":"list"}"#, Some("Listing the artifacts")),
        ("Artifact", r#"{"action":"list","scope":"files"}"#, Some("Listing the artifact's files")),
        ("Artifact", r#"{"action":"read"}"#, Some("Reading the artifact")),
        ("Artifact", r#"{"action":"read","path":"project/index.html"}"#, Some("Reading index.html in the artifact")),
        ("Artifact", r#"{"action":"publish","title":"Dashboard","type_url":"https://t"}"#, Some("Creating the artifact Dashboard")),
        ("Artifact", r#"{"action":"publish","title":"Dashboard"}"#, Some("Publishing Dashboard")),
        ("Artifact", r#"{"file_path":"/tmp/out/report.html"}"#, Some("Publishing report.html")),
        ("Artifact", r#"{"file_path":"/tmp/out/ "}"#, Some("Publishing")),
        ("Artifact", r#"{"action":"other"}"#, Some("Publishing the artifact")),
        ("Unknown", r#"{"a":1}"#, None),
        ("constructorx", r#"{}"#, None),
        ("Read", r#"null"#, Some("Reading a file")),
        ("Read", r#"["x"]"#, Some("Reading a file")),
        ("Bash", r#""ls""#, Some("Running a command")),
        ("mcp__notes__read_item", r#"{}"#, Some("notes: read item")),
        ("mcp__notes__read_item", r#"{"name":"Roadmap"}"#, Some("notes: read item · Roadmap")),
        ("mcp__notes__read_item", r#"{"title":"tttttttttttttttttttttttttttttttttttttttttttttttttttttttttttttttttttttt","name":"short"}"#, Some("notes: read item · short")),
        ("mcp__notes__read_item", r#"{"query":"qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq"}"#, Some("notes: read item · qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq…")),
        ("mcp__team-tasks__task_get", r#"{"key":"TT-12"}"#, Some("team tasks: task get · TT-12")),
        ("mcp__linear-server__get_issue", r#"{"url":"https://linear.app/x"}"#, Some("Linear: get issue · https://linear.app/x")),
        ("mcp__elevenlabs__text_to_speech", r#"{}"#, Some("ElevenLabs: text to speech")),
        ("mcp__claude_ai_Claude_Docs__batch", r#"{}"#, Some("Claude Docs: batch")),
        ("mcp__claude_ai_Google_Drive__search_files", r#"{"query":"notes"}"#, Some("Google Drive: search files · notes")),
        ("mcp__my-server_x__do__it", r#"{}"#, Some("my server x: do it")),
        ("mcp__claude-artifacts__guide", r#"{}"#, Some("Reading the Claude Design guide")),
        ("mcp__claude-artifacts__guide", r#"{"intent":" charts "}"#, Some("Reading the Claude Design guide ( charts )")),
        ("mcp__claude-artifacts__list_types", r#"{}"#, Some("Listing the artifact types")),
        ("mcp__claude-artifacts__list_types", r#"{"query":"deck"}"#, Some("Searching for artifact types: deck")),
        ("mcp__claude-artifacts__describe_type", r#"{"file":"types/deck/TYPE.md"}"#, Some("Reading the artifact type (TYPE.md)")),
        ("mcp__claude-artifacts__describe_type", r#"{}"#, Some("Reading the artifact type")),
        ("mcp__claude-artifacts__list_artifacts", r#"{"type":"deck"}"#, Some("Listing the artifacts (deck)")),
        ("mcp__claude-artifacts__list_artifacts", r#"{}"#, Some("Listing the artifacts")),
        ("mcp__claude-artifacts__get_artifact", r#"{}"#, Some("Opening the artifact")),
        ("mcp__claude-artifacts__read_artifact", r#"{}"#, Some("Reading the artifact")),
        ("mcp__claude-artifacts__read_shared_artifact", r#"{"artifact_title":"Plan"}"#, Some("Reading the artifact Plan")),
        ("mcp__claude-artifacts__read_shared_artifact", r#"{}"#, Some("Reading a shared artifact")),
        ("mcp__claude-artifacts__create_from_type", r#"{"title":"New deck"}"#, Some("Creating the artifact New deck")),
        ("mcp__claude-artifacts__create_from_type", r#"{}"#, Some("Creating an artifact")),
        ("mcp__claude-artifacts__list_files", r#"{}"#, Some("Listing the artifact's files")),
        ("mcp__claude-artifacts__read_file", r#"{"path":"project/app.js"}"#, Some("Reading app.js in the artifact")),
        ("mcp__claude-artifacts__read_file", r#"{"path":"project/"}"#, Some("Reading a file in the artifact")),
        ("mcp__claude-artifacts__read_file", r#"{}"#, Some("Reading a file in the artifact")),
        ("mcp__claude-artifacts__edit_version", r#"{"path":"project/app.js","edits":[1,2]}"#, Some("Editing app.js (2 edits)")),
        ("mcp__claude-artifacts__edit_version", r#"{"path":"project/","edits":[1]}"#, Some("Editing")),
        ("mcp__claude-artifacts__edit_version", r#"{}"#, Some("Editing the artifact")),
        ("mcp__claude-artifacts__publish_files", r#"{"label":"Version 2"}"#, Some("Publishing: Version 2")),
        ("mcp__claude-artifacts__publish_files", r#"{"files":[1]}"#, Some("Publishing 1 file to the artifact")),
        ("mcp__claude-artifacts__publish_files", r#"{"files":[1,2]}"#, Some("Publishing 2 files to the artifact")),
        ("mcp__claude-artifacts__publish_files", r#"{}"#, Some("Publishing to the artifact")),
        ("mcp__claude-artifacts__publish_version", r#"{"title":"v3"}"#, Some("Publishing v3")),
        ("mcp__claude-artifacts__publish_version", r#"{}"#, Some("Publishing a version")),
        ("mcp__claude-artifacts__upload_asset", r#"{"files":[{"name":" a.png "},{"name":""},null,{"name":"b.png"}]}"#, Some("Uploading a.png, b.png")),
        ("mcp__claude-artifacts__upload_asset", r#"{}"#, Some("Uploading files to the artifact")),
        ("mcp__claude-artifacts__read_comments", r#"{}"#, Some("Reading the artifact's comments")),
        ("mcp__claude-artifacts__reply_comment", r#"{}"#, Some("Replying to a comment")),
        ("mcp__claude-artifacts__reply_shared_comment", r#"{}"#, Some("Replying to a comment")),
        ("mcp__claude-artifacts__resolve_comment", r#"{}"#, Some("Resolving a comment")),
        ("mcp__claude-artifacts__db_query", r#"{"collection":"tasks"}"#, Some("Querying tasks in the artifact")),
        ("mcp__claude-artifacts__db_query", r#"{}"#, Some("Querying the artifact's data")),
        ("mcp__claude-artifacts__db_list", r#"{"collection":"tasks"}"#, Some("Listing tasks in the artifact")),
        ("mcp__claude-artifacts__db_list", r#"{}"#, Some("Listing the artifact's data")),
        ("mcp__claude-artifacts__db_get", r#"{}"#, Some("Reading the artifact's data")),
        ("mcp__claude-artifacts__db_write", r#"{"ops":[1]}"#, Some("Writing 1 change to the artifact's data")),
        ("mcp__claude-artifacts__db_write", r#"{"ops":[1,2]}"#, Some("Writing 2 changes to the artifact's data")),
        ("mcp__claude-artifacts__db_write", r#"{}"#, Some("Writing to the artifact's data")),
        ("mcp__claude-artifacts__db_whoami", r#"{}"#, Some("Checking access to the artifact's data")),
        ("mcp__claude-artifacts__describe_capabilities", r#"{}"#, Some("Reading the artifact's capabilities")),
        ("mcp__claude-artifacts__declare_capabilities", r#"{}"#, Some("Declaring the artifact's capabilities")),
        ("mcp__claude-artifacts__new_tool_x", r#"{}"#, Some("Claude Design: new tool x")),
        ("Bash", r#"{"description":"éééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééé"}"#, Some("ééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééééé…")),
        ("Bash", r#"{"description":"😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀"}"#, Some("😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀😀")),
    ];

    #[test]
    fn labels_match_the_node_worker() {
        let ctx = ctx();
        for (name, input, expected) in CASES {
            let input: Value = serde_json::from_str(input).unwrap();
            assert_eq!(
                describe_call(name, &input, &ctx).as_deref(),
                *expected,
                "{name} {input}"
            );
        }
    }

    #[test]
    fn paths_shorten_only_with_a_folder() {
        let read = |file: &str, cwd: Option<&str>, home: Option<&str>| {
            let ctx = LabelCtx {
                cwd: cwd.map(str::to_string),
                home: home.map(str::to_string),
            };
            describe_call("Read", &json!({ "file_path": file }), &ctx).unwrap()
        };
        assert_eq!(
            read("/home/u/proj/src/main.rs", None, None),
            "Reading /home/u/proj/src/main.rs"
        );
        // Home alone does not shorten: the JS looks at it only with a folder.
        assert_eq!(
            read("/home/u/proj/src/main.rs", None, Some("/home/u")),
            "Reading /home/u/proj/src/main.rs"
        );
        assert_eq!(
            read("/home/u/notes.md", Some("/srv/app"), Some("/home/u")),
            "Reading ~/notes.md"
        );
        assert_eq!(
            read("/srv/app/x/y.rs", Some("/srv/app/"), Some("/home/u")),
            "Reading x/y.rs"
        );
        // The folder itself is no relative path: home applies.
        assert_eq!(
            read("/srv/app", Some("/srv/app"), Some("/srv")),
            "Reading ~/app"
        );
        assert_eq!(
            read("/srv/other/z", Some("/srv/app"), None),
            "Reading /srv/other/z"
        );
        assert_eq!(
            read("/srv/app/a", Some(""), Some("/srv")),
            "Reading /srv/app/a"
        );
    }

    #[test]
    fn a_streaming_call_gets_the_generic_label() {
        let ctx = LabelCtx::default();
        assert_eq!(
            describe_call("Bash", &json!({}), &ctx).as_deref(),
            Some("Running a command")
        );
        assert_eq!(
            describe_call("Bash", &Value::Null, &ctx).as_deref(),
            Some("Running a command")
        );
        assert_eq!(describe_call("Nope", &json!({}), &ctx), None);
        let partial = Value::Object(partial_fields(r#"{"command":"cargo test","descr"#));
        assert_eq!(
            describe_call("Bash", &partial, &ctx).as_deref(),
            Some("Running cargo test")
        );
    }

    #[test]
    fn partial_fields_take_the_whole_strings_so_far() {
        #[rustfmt::skip]
        let cases: &[(&str, &str)] = &[
            ("{\"command\":\"ls\",\"descr", "{\"command\":\"ls\"}"),
            ("{\"command\":\"ls -la\",\"description\":\"List", "{\"command\":\"ls -la\"}"),
            ("{\"command\":\"echo \\\"hi\\\"\\n\",\"description\":\"Echo\"}", "{\"command\":\"echo \\\"hi\\\"\\n\",\"description\":\"Echo\"}"),
            ("{\"a\":\"1\",\"a\":\"2\"}", "{\"a\":\"1\"}"),
            ("{\"a\":\"\\x\",\"a\":\"ok\"}", "{\"a\":\"ok\"}"),
            ("{ \"file_path\" :\n \"/tmp/x\" , \"limit\": 5, \"edits\":[{\"old_string\":\"a\",\"new_string\":\"b\"}]}", "{\"file_path\":\"/tmp/x\",\"old_string\":\"a\",\"new_string\":\"b\"}"),
            ("{\"emoji\":\"\\ud83d\\ude00\",\"accent\":\"ação\"}", "{\"emoji\":\"😀\",\"accent\":\"ação\"}"),
            ("{\"k1\":\"v\",\"9x\":\"n\",\"ok_\":\"y\"}", "{\"ok_\":\"y\"}"),
            ("{\"text\":\"line\nbreak\",\"next\":\"fine\"}", "{\"next\":\"fine\"}"),
            ("", "{}"),
            ("{\"unterminated\":\"abc", "{}"),
            ("{\"esc\":\"a\\\\\",\"after\":\"b\"}", "{\"esc\":\"a\\\\\",\"after\":\"b\"}"),
        ];
        for (json, expected) in cases {
            let expected: Value = serde_json::from_str(expected).unwrap();
            let got = Value::Object(partial_fields(json));
            assert_eq!(got, expected, "{json:?}");
            // The key order is the order the fields came in.
            let keys: Vec<&String> = got.as_object().unwrap().keys().collect();
            assert_eq!(
                keys,
                expected.as_object().unwrap().keys().collect::<Vec<_>>(),
                "{json:?}"
            );
        }
    }

    #[test]
    fn labels_clip_to_ninety_utf16_units() {
        let label = describe_call(
            "Bash",
            &json!({ "description": "é".repeat(100) }),
            &LabelCtx::default(),
        )
        .unwrap();
        assert_eq!(label, format!("{}…", "é".repeat(89)));
        // An emoji is two units in JavaScript; the cut does not split one.
        let label = describe_call(
            "Bash",
            &json!({ "description": "😀".repeat(46) }),
            &LabelCtx::default(),
        )
        .unwrap();
        assert_eq!(label, format!("{}…", "😀".repeat(44)));
    }

    fn acme() -> LabelCtx {
        LabelCtx {
            cwd: Some("/home/dev/acme/acme-web".into()),
            home: Some("/home/dev".into()),
        }
    }

    // Prevents: a request's plain line reading as a label ("Running npm
    // test") or naming a path the card's reader cannot place (D19).
    #[test]
    fn card_text_hides_no_characters() {
        // Prevents: a command that reads one way on the card and runs
        // another (a right-to-left override, a zero-width space, an escape
        // sequence that redraws the line).
        let tricky = "rm -rf \u{202E}gnp.txt\u{202C} build\u{200B}\u{FEFF}\u{2066}x\u{2069}\x1b[2K\u{85}\tok\nnext";
        assert_eq!(sanitize(tricky, false), "rm -rf gnp.txt buildx[2K oknext");
        assert_eq!(sanitize(tricky, true), "rm -rf gnp.txt buildx[2K ok\nnext");
        let mut v = serde_json::json!({ "a": ["x\u{200F}y"], "b": { "c": "1\r2" } });
        sanitize_value(&mut v, false);
        assert_eq!(v, serde_json::json!({ "a": ["xy"], "b": { "c": "12" } }));
        let input = serde_json::json!({ "command": "echo \u{202E}hi" });
        let line = plain("Bash", &input, &LabelCtx::default(), "acme", false);
        assert_eq!(line, "Run echo hi in acme");
        // The Arabic letter mark, the word joiner, a soft hyphen, the
        // invisible operators and the tag characters that can carry hidden
        // ASCII (PR #2225 review).
        let hidden = "r\u{00AD}m\u{061C} -\u{2060}rf\u{2062} x\u{E0041}\u{E0042}\u{FE0F}";
        assert_eq!(sanitize(hidden, false), "rm -rf x");
    }

    #[test]
    fn a_requests_plain_line_is_imperative() {
        let ctx = acme();
        let plain = |tool: &str, input: Value| plain(tool, &input, &ctx, "acme-web", false);
        assert_eq!(
            plain(
                "Bash",
                json!({ "command": "npm test", "description": "Run the tests" })
            ),
            "Run npm test in acme-web"
        );
        assert_eq!(
            plain("Bash", json!({ "command": "npm ci\nnpm test" })),
            "Run npm ci … in acme-web"
        );
        assert_eq!(
            plain(
                "Edit",
                json!({ "file_path": "/home/dev/acme/acme-web/src/billing.ts" })
            ),
            "Edit src/billing.ts"
        );
        assert_eq!(
            plain(
                "Write",
                json!({ "file_path": "/home/dev/acme/acme-api/src/retry.ts" })
            ),
            "Create ../acme-api/src/retry.ts"
        );
        assert_eq!(
            super::plain(
                "Write",
                &json!({ "file_path": "/home/dev/acme/acme-web/src/billing.ts" }),
                &ctx,
                "acme-web",
                true
            ),
            "Overwrite src/billing.ts"
        );
        assert_eq!(
            plain("Read", json!({ "file_path": "/etc/hosts" })),
            "Read /etc/hosts"
        );
        assert_eq!(
            plain("Read", json!({ "file_path": "/home/dev/notes/a/b/c.md" })),
            "Read ../../notes/a/b/c.md"
        );
        assert_eq!(
            plain(
                "WebFetch",
                json!({ "url": "https://docs.acme.dev/webhooks", "prompt": "x" })
            ),
            "Fetch docs.acme.dev/webhooks"
        );
        assert_eq!(
            plain("WebSearch", json!({ "query": "acme retries" })),
            "Search the web for acme retries"
        );
        assert_eq!(
            plain("mcp__tracker__create_ticket", json!({ "title": "x" })),
            "Create a ticket in tracker"
        );
        assert_eq!(
            plain(
                "mcp__tracker__read_all_comments",
                json!({ "ticket": "ACME-42" })
            ),
            "Read all comments in tracker"
        );
        assert_eq!(
            plain("mcp__tracker__add_issue", json!({})),
            "Add an issue in tracker"
        );
        assert_eq!(
            plain("Task", json!({ "description": "Update billing tests" })),
            "Start the sub-agent Update billing tests"
        );
        assert_eq!(plain("Frobnicate", json!({})), "Use Frobnicate");
        let long = plain("Bash", json!({ "command": "x".repeat(300) }));
        assert!(long.chars().count() <= PLAIN_MAX, "{long}");
    }
}
