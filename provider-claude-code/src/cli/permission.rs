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

use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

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
/// The conversation choice that allows this call's rule and every edit.
pub const THIS_AND_EDITS_SESSION: &str = "Always allow this and all edits in this conversation";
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

    /// The project folder and every added folder, resolved.
    pub fn resolved_dirs(&self) -> Vec<PathBuf> {
        std::iter::once(&self.cwd)
            .chain(self.dirs.iter())
            .filter(|d| !d.is_empty())
            .filter_map(|d| resolve(d))
            .collect()
    }

    /// Whether `path` (relative to the project folder unless absolute) is
    /// outside the project folder and every added folder, symbolic links
    /// resolved on both sides. A path that cannot be resolved is outside.
    pub fn outside(&self, path: &str) -> bool {
        if self.cwd.is_empty() {
            return false;
        }
        let full = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("{}/{path}", self.cwd)
        };
        let Some(real) = resolve(&full) else {
            return true;
        };
        !self.resolved_dirs().iter().any(|dir| real.starts_with(dir))
    }
}

/// How many symbolic links [`resolve`] follows before it gives up.
const LINKS_MAX: usize = 40;

/// Folders of macOS's root with nothing in them that still open any file:
/// `/.vol` by the numbers of its disk and its inode, the others by its path.
const BACK_WAYS: [&str; 3] = [".vol", ".nofollow", ".resolve"];

/// What `/dev` has that is a file like any other, or tells nothing: the rest
/// of it is a disk, a terminal, or what a process has open.
const DEVICES: [&str; 6] = ["null", "zero", "full", "random", "urandom", "shm"];

/// `path` (absolute) as the file system reaches it: the longest prefix that
/// exists, every symbolic link in it resolved (a dangling link's target
/// too), and the rest folded (`.` dropped, `..` one folder up). None when
/// `path` is not absolute, a part cannot be read (no permission, a loop) or
/// it goes through one of [`BACK_WAYS`].
pub fn resolve(path: &str) -> Option<PathBuf> {
    follow(Path::new(path), 0)
}

/// Whether `path` (absolute), or a link on its way, does not say which file
/// it opens, so that no rule on that file knows it: through [`BACK_WAYS`],
/// `/proc`, or what is in `/dev` but [`DEVICES`]. `/proc/self/cwd` and
/// `/dev/fd` are others to the program that opens them than to the one that
/// asks here, `/proc/<pid>` tells of another process, `/dev/sda` is every
/// file of a disk.
pub fn goes_a_back_way(path: &str) -> bool {
    let parts = |path: &Path| -> Vec<OsString> {
        let parts = path.components().rev();
        let parts = parts.filter(|part| *part != Component::CurDir);
        parts.map(|part| part.as_os_str().to_owned()).collect()
    };
    // Link by link: the system would follow them all, and as this process.
    let mut left = parts(Path::new(path));
    let mut at = PathBuf::new();
    let mut links = 0;
    while let Some(part) = left.pop() {
        if part == ".." {
            at.pop();
            continue;
        }
        // A `/` starts again.
        at.push(&part);
        if starts_a_back_way(&at) {
            return true;
        }
        if let Ok(target) = std::fs::read_link(&at) {
            links += 1;
            if links > LINKS_MAX {
                return false;
            }
            at.pop();
            left.extend(parts(&target));
        }
    }
    false
}

/// Whether the last part of `at` is where a way that [`goes_a_back_way`]
/// names starts.
fn starts_a_back_way(at: &Path) -> bool {
    let (Some(folder), Some(name)) = (at.parent(), at.file_name()) else {
        return false;
    };
    let name = name.to_string_lossy().to_lowercase();
    let is_in = |of: &str| folder.as_os_str().eq_ignore_ascii_case(of);
    BACK_WAYS.contains(&name.as_str())
        || (is_in("/") && name == "proc")
        || (is_in("/dev") && !DEVICES.contains(&name.as_str()))
}

/// Whether a program that reads all that `folder`, a resolved path, holds
/// [`goes_a_back_way`].
pub fn holds_a_back_way(folder: &Path) -> bool {
    [Path::new("/"), Path::new("/dev")].contains(&folder)
}

fn is_a_back_way(path: &Path) -> bool {
    path.components().any(|part| match part {
        Component::Normal(name) => {
            BACK_WAYS.contains(&name.to_string_lossy().to_lowercase().as_str())
        }
        _ => false,
    })
}

/// `path` without the folder where macOS has the disk itself, through which
/// each file has a second path: `/System/Volumes/Data/Users/ana/web/.env` is
/// `/Users/ana/web/.env`. As it is when the two are not the same file.
fn by_its_first_path(path: PathBuf) -> PathBuf {
    let mut parts = path.components();
    let disk = ["system", "volumes", "data"].iter().all(|folder| {
        let part = parts.find(|part| matches!(part, Component::Normal(_)));
        part.is_some_and(|part| part.as_os_str().eq_ignore_ascii_case(folder))
    });
    let first = Path::new("/").join(parts.as_path());
    let file = |path: &Path| std::fs::metadata(path).map(|at| (at.dev(), at.ino())).ok();
    let there = file(&path);
    match disk && first != Path::new("/") && (there.is_none() || there == file(&first)) {
        true => first,
        false => path,
    }
}

fn follow(path: &Path, links: usize) -> Option<PathBuf> {
    if !path.is_absolute() || links > LINKS_MAX || is_a_back_way(path) {
        return None;
    }
    let parts: Vec<Component> = path.components().collect();
    for n in (1..=parts.len()).rev() {
        let prefix: PathBuf = parts[..n].iter().collect();
        match std::fs::canonicalize(&prefix) {
            Ok(real) => {
                let real = by_its_first_path(fold(real, &parts[n..]));
                return (!is_a_back_way(&real)).then_some(real);
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                // A link whose target is not there yet: a write through it
                // creates the target.
                if let Ok(meta) = std::fs::symlink_metadata(&prefix)
                    && meta.file_type().is_symlink()
                {
                    let target = std::fs::read_link(&prefix).ok()?;
                    let parent = prefix.parent().unwrap_or(Path::new("/"));
                    let mut next = parent.join(target);
                    for part in &parts[n..] {
                        next.push(part.as_os_str());
                    }
                    return follow(&next, links + 1);
                }
            }
            Err(_) => return None,
        }
    }
    None
}

/// `base` with `rest` added part by part: `.` dropped, `..` one folder up.
fn fold(mut base: PathBuf, rest: &[Component]) -> PathBuf {
    for part in rest {
        match part {
            Component::ParentDir => {
                base.pop();
            }
            Component::Normal(name) => base.push(name),
            _ => {}
        }
    }
    base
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
    /// The choice the harness gives a call of iii's in a conversation with
    /// limits (`limited.rs`): it keeps what that one says, not Claude Code.
    pub here: Option<Value>,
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
            here: None,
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

    /// The address a `fetch` request reaches.
    fn address(&self) -> String {
        let address = match self.tool.as_str() {
            "Monitor" => labels::socket(&self.input),
            _ => self.text("url"),
        };
        address.unwrap_or_default()
    }
}

/// `kind` and `kind_label` (contract §1.2).
pub fn kind(req: &Request, exists: bool) -> (&'static str, String) {
    if let Some(rest) = req.tool.strip_prefix("mcp__") {
        let server = rest.split("__").next().unwrap_or(rest);
        return ("mcp", format!("MCP tool · {}", labels::server_name(server)));
    }
    match req.tool.as_str() {
        "Bash" => ("shell", "Bash command".into()),
        // It runs a command, or opens a WebSocket.
        "Monitor" if req.text("command").is_some() => ("shell", "Monitor command".into()),
        "Monitor" if labels::socket(&req.input).is_some() => ("fetch", "Monitor WebSocket".into()),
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
    // An empty text has no lines: an insertion removes none.
    let split = |text: &str| -> Vec<String> {
        if text.is_empty() {
            Vec::new()
        } else {
            text.split('\n').map(str::to_string).collect()
        }
    };
    let (a, b) = (split(old), split(new));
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
    let (kind, _) = kind(req, exists);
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
            let head: Vec<(String, bool)> = lines.iter().take(6).map(|l| cut(l, 400)).collect();
            // Also a line cut short: the preview is not the whole content.
            let cut_short = head.iter().any(|(_, truncated)| *truncated);
            d.insert(
                "head".into(),
                json!(head.into_iter().map(|(l, _)| l).collect::<Vec<_>>()),
            );
            if lines.len() > 6 || cut_short {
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
            let url = req.address();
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
    // What else a Monitor says (a WebSocket's protocols) has no field above.
    if req.tool == "Monitor" {
        let mut rest = i.clone();
        // A second copy would have a long command cut sooner than Bash's.
        if let ("shell", Some(rest)) = (kind, rest.as_object_mut()) {
            rest.remove("command");
            rest.remove("description");
        }
        d.insert("input".into(), small_json(&rest, 2048));
    }
    Value::Object(d)
}

/// The simple commands of a shell line, as words: the parts between `;`,
/// `&`, `|`, line breaks, parentheses (`$(…)`, `<(…)`) and backticks, with
/// quotes dropped, without what runs another command first (`sudo`, `env`,
/// `command`, `exec`, `nohup`, `time`, `nice`, `xargs`, `NAME=value`), and
/// the program as its bare name (`/bin/rm` and `\rm` read `rm`). Loose on
/// purpose: a mark too many is safe, a missed one is not.
pub fn simple_commands(line: &str) -> Vec<Vec<String>> {
    line.split([';', '&', '|', '\n', '(', ')', '`'])
        .filter_map(|part| {
            let words: Vec<String> = part
                .split_whitespace()
                .map(|w| w.replace(['"', '\''], ""))
                .filter(|w| !w.is_empty())
                .collect();
            let words = unwrapped(&words);
            let (program, args) = words.split_first()?;
            let program = program.trim_start_matches('\\');
            let program = program.rsplit('/').next().unwrap_or(program);
            if program.is_empty() || program == "$" || program == "<" || program == ">" {
                return None;
            }
            let mut out = vec![program.to_string()];
            out.extend(args.iter().cloned());
            Some(out)
        })
        .collect()
}

/// `words` without the leading wrappers that run the command after them.
fn unwrapped(words: &[String]) -> &[String] {
    let mut at = 0;
    let assignment = |w: &str| {
        w.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    };
    while let Some(word) = words.get(at) {
        // The shell's own words before a command (`do rm …`, `if rm …`).
        if matches!(
            word.as_str(),
            "if" | "then" | "else" | "elif" | "do" | "while" | "until" | "!" | "{"
        ) {
            at += 1;
            continue;
        }
        let bare = word.trim_start_matches('\\');
        let bare = bare.rsplit('/').next().unwrap_or(bare);
        let takes_value: &[&str] = match bare {
            "sudo" | "doas" => &["-u", "-g", "-C", "-h", "-p", "-U"],
            "nice" => &["-n"],
            "xargs" => &["-I", "-n", "-P", "-L", "-d", "-a", "-s", "-E"],
            "env" | "command" | "exec" | "nohup" | "time" | "builtin" | "stdbuf" => &[],
            _ if assignment(word) => {
                at += 1;
                continue;
            }
            _ => break,
        };
        at += 1;
        while let Some(flag) = words.get(at) {
            if !(flag.starts_with('-') || (bare == "env" && assignment(flag))) {
                break;
            }
            at += 1;
            if takes_value.contains(&flag.as_str()) {
                at += 1;
            }
        }
    }
    &words[at.min(words.len())..]
}

/// A git command's subcommand and its arguments (`-C dir`, `-c k=v` skipped).
fn git_sub(args: &[String]) -> Option<(&str, &[String])> {
    let mut at = 0;
    while let Some(word) = args.get(at) {
        if word == "-C" || word == "-c" {
            at += 2;
        } else if word.starts_with('-') {
            at += 1;
        } else {
            return Some((word.as_str(), &args[at + 1..]));
        }
    }
    None
}

/// A short-flag word (`-fd`) holding `letter`, or the long flag `long`.
fn has_flag(args: &[String], letter: char, long: &str) -> bool {
    args.iter().any(|a| {
        a == long
            || a.starts_with(&format!("{long}="))
            || (a.starts_with('-') && !a.starts_with("--") && a[1..].contains(letter))
    })
}

/// Whether `command` sends output over a file (`>`, `>|`, `&>`, `2>`)
/// outside quotes: what the file held is gone. Not an append (`>>`), a
/// copy of a descriptor (`2>&1`), a process substitution (`>(…)`), a
/// read-write open (`<>`) or a device under `/dev`.
fn overwrites_file(command: &str) -> bool {
    let chars: Vec<char> = command.chars().collect();
    // The quotes of each command substitution (`$(…)`, backticks), which
    // runs as a command of its own even inside double quotes: a context
    // per open one, `(` a nested parenthesis, `` ` `` a backtick.
    let mut subs: Vec<(char, bool, bool)> = vec![(' ', false, false)];
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let depth = subs.len() - 1;
        let (kind, single, double) = subs[depth];
        match c {
            '\\' if !single => {
                i += 2;
                continue;
            }
            '\'' if !double => subs[depth].1 = !single,
            '"' if !single => subs[depth].2 = !double,
            '$' if !single && chars.get(i + 1) == Some(&'(') => {
                if chars.get(i + 2) == Some(&'(') && arithmetic(&chars[i + 3..]) {
                    // `$((…))`: its `>` compares; a `$(…)` inside still runs.
                    subs.extend([('a', false, false), ('a', false, false)]);
                    i += 3;
                } else {
                    subs.push(('(', false, false));
                    i += 2;
                }
                continue;
            }
            '(' if !single && !double && matches!(kind, '(' | 'a') => {
                subs.push((kind, false, false));
            }
            ')' if !single && !double && matches!(kind, '(' | 'a') => {
                subs.pop();
            }
            '`' if !single => {
                if kind == '`' {
                    subs.pop();
                } else {
                    subs.push(('`', false, false));
                }
            }
            '>' if !single && !double && kind != 'a' => {
                let after = chars.get(i + 1).copied();
                let before = i.checked_sub(1).map(|b| chars[b]);
                if after == Some('>') {
                    // An append: skip both.
                    i += 2;
                    continue;
                }
                if before == Some('<') || after == Some('(') {
                    i += 1;
                    continue;
                }
                // `>&2` and `>&-` copy or close a descriptor; `>&file` is
                // `&>file`.
                let mut j = i + 1 + usize::from(matches!(after, Some('|') | Some('&')));
                while chars
                    .get(j)
                    .is_some_and(|c| c.is_whitespace() && *c != '\n')
                {
                    j += 1;
                }
                let target: String = chars[j.min(chars.len())..]
                    .iter()
                    .take_while(|c| !c.is_whitespace() && !matches!(c, ';' | '&' | '|' | ')'))
                    .collect();
                let target = target.trim_matches(['"', '\'']);
                let descriptor = after == Some('&')
                    && (target == "-" || target.chars().all(|c| c.is_ascii_digit()));
                if !target.is_empty() && !descriptor && !target.starts_with("/dev/") {
                    return true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// Whether what follows a `$((` is arithmetic: its parentheses close with
/// `))`. A quote, a backtick or an escape in it reads as a command
/// substitution (`$((ls) > f)` is one), whose redirects count.
fn arithmetic(rest: &[char]) -> bool {
    let mut depth = 2;
    for (n, c) in rest.iter().enumerate() {
        match c {
            '\'' | '"' | '`' | '\\' => return false,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 1 {
                    return rest.get(n + 1) == Some(&')');
                }
            }
            _ => {}
        }
    }
    false
}

/// A command that deletes or overwrites.
pub fn destructive_command(command: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)>\s*/dev/(sd|nvme|disk|hd)|\bdrop\s+(table|database|schema)\b")
            .unwrap()
    });
    if RE.is_match(command) || overwrites_file(command) {
        return true;
    }
    simple_commands(command).iter().any(|words| {
        let args = &words[1..];
        match words[0].as_str() {
            "rm" | "shred" | "truncate" | "dd" => true,
            p if p.starts_with("mkfs") => true,
            "chmod" | "chown" => has_flag(args, 'R', "--recursive"),
            "find" => {
                args.iter().any(|a| a == "-delete")
                    || args.windows(2).any(|w| {
                        (w[0] == "-exec" || w[0] == "-execdir")
                            && w[1].rsplit('/').next() == Some("rm")
                    })
            }
            "git" => match git_sub(args) {
                Some(("push", rest)) => {
                    has_flag(rest, 'f', "--force")
                        || rest
                            .iter()
                            .any(|a| a.starts_with("--force") || a.starts_with('+'))
                }
                Some(("reset", rest)) => rest.iter().any(|a| a == "--hard"),
                Some(("clean", rest)) => has_flag(rest, 'f', "--force"),
                _ => false,
            },
            _ => false,
        }
    })
}

/// A command that runs code it downloads (`curl … | sh`, `bash <(curl …)`,
/// `sh -c "$(wget -O- …)"`).
pub fn runs_downloaded_code(command: &str) -> bool {
    // Every pipeline whose later stage runs, through any wrapper
    // (`env sh`, `sudo -u root bash`), a shell or an interpreter, after an
    // earlier stage that downloads.
    let fetches = |stage: &str| {
        simple_commands(stage)
            .iter()
            .any(|w| matches!(w[0].as_str(), "curl" | "wget" | "fetch"))
    };
    let interprets = |stage: &str| {
        simple_commands(stage).first().is_some_and(|w| {
            let p = w[0].as_str();
            matches!(
                p,
                "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" | "perl" | "ruby" | "node"
            ) || p
                .strip_prefix("python")
                .is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
        })
    };
    // `|&` pipes stderr too; each stage read once, after a download or not.
    let piped = command
        .replace("||", ";")
        .replace("|&", "|")
        .split([';', '&', '\n'])
        .any(|line| {
            let mut fetched = false;
            line.split('|').any(|stage| {
                let runs = fetched && interprets(stage);
                fetched |= fetches(stage);
                runs
            })
        });
    if piped {
        return true;
    }
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        let shell = r"(\S*/)?((ba|z|da|k)?sh|fish|python[0-9.]*|perl|ruby|node)\b";
        regex::Regex::new(&format!(
            r#"(?i)\b(curl|wget|fetch)\b[^;&|\n]*\|\s*(sudo\s+(-\S+\s+)*)?{shell}|\b((ba|z|da|k)?sh|source|\.)\s+<\(\s*(curl|wget)\b|\b((ba|z|da|k)?sh\s+-c|eval)\s+["']?\$\(\s*(curl|wget)\b"#
        ))
        .unwrap()
    });
    RE.is_match(command)
}

/// The host a network command reaches (`curl https://x/…`, `ssh me@x`,
/// `git clone git@x:…`), or "" when it names none; None when the command
/// reaches no other machine.
pub fn network_host(command: &str) -> Option<String> {
    let host_of = |word: &str| -> String {
        if word.contains("://") {
            return labels::url::host_and_path(word)
                .map(|(h, _)| h)
                .unwrap_or_default();
        }
        let word = word.rsplit('@').next().unwrap_or(word);
        word.split([':', '/']).next().unwrap_or(word).to_string()
    };
    let remote = |word: &str| {
        word.contains("://") || (!word.starts_with(['/', '.', '-', '~']) && word.contains(':'))
    };
    for words in simple_commands(command) {
        let args: Vec<&str> = words[1..].iter().map(String::as_str).collect();
        let operand = || args.iter().find(|a| !a.starts_with('-')).copied();
        let found = match words[0].as_str() {
            "curl" | "wget" => Some(
                args.iter()
                    .find(|a| a.contains("://"))
                    .or_else(|| args.iter().find(|a| !a.starts_with('-') && a.contains('.')))
                    .map(|a| host_of(a))
                    .unwrap_or_default(),
            ),
            "ssh" | "sftp" | "telnet" => Some(operand().map(host_of).unwrap_or_default()),
            "nc" | "ncat" | "netcat" => Some(operand().map(str::to_string).unwrap_or_default()),
            "scp" => Some(
                args.iter()
                    .find(|a| remote(a))
                    .map(|a| host_of(a))
                    .unwrap_or_default(),
            ),
            "rsync" => args.iter().find(|a| remote(a)).map(|a| host_of(a)),
            "git" => match git_sub(&words[1..]) {
                Some(("clone", rest)) => Some(
                    rest.iter()
                        .find(|a| !a.starts_with('-'))
                        .map(|a| host_of(a))
                        .unwrap_or_default(),
                ),
                _ => None,
            },
            _ => None,
        };
        if let Some(host) = found {
            return Some(labels::sanitize(&host, false));
        }
    }
    None
}

/// Verbs of an MCP tool that changes something.
const WRITE_VERBS: [&str; 34] = [
    "create", "update", "add", "post", "send", "delete", "remove", "edit", "set", "merge", "close",
    "assign", "write", "publish", "comment", "reply", "move", "archive", "confirm", "save",
    "share", "submit", "approve", "deploy", "run", "execute", "upsert", "put", "start", "restart",
    "transfer", "release", "drop", "destroy",
];
const DELETE_VERBS: [&str; 5] = ["delete", "remove", "archive", "drop", "destroy"];
/// A tool name's first word that reads (`read_comment`, `get_release`).
const READ_VERBS: [&str; 15] = [
    "get", "read", "list", "search", "fetch", "find", "query", "view", "show", "describe",
    "lookup", "retrieve", "load", "browse", "download",
];
/// Write verbs that are also things, read after a [`READ_VERBS`] word
/// (`read_comment` reads a comment, it posts none).
const NOUN_VERBS: [&str; 10] = [
    "comment", "reply", "post", "release", "share", "run", "set", "merge", "deploy", "archive",
];

/// A tool name's words, lower case: split at `_`, `-`, `.`, spaces and
/// camelCase humps (`createTicket` reads `create`, `ticket`).
fn tool_words(tool: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut prev: Option<char> = None;
    for c in tool.chars() {
        if matches!(c, '_' | '-' | '.' | ' ' | '/') {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
        } else {
            if c.is_uppercase()
                && prev.is_some_and(|p| p.is_lowercase() || p.is_ascii_digit())
                && !word.is_empty()
            {
                words.push(std::mem::take(&mut word));
            }
            word.extend(c.to_lowercase());
        }
        prev = Some(c);
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

fn mark(mark: &str, tone: &str, text: String) -> Value {
    json!({ "mark": mark, "tone": tone, "text": labels::sanitize(&text, false) })
}

/// The folder a file rule's content names when it is absolute
/// (`//abs/folder/**` reads `/abs/folder`, `~/x/**` reads `<home>/x`); None
/// for a path relative to a settings file or the project.
fn rule_path(content: &str, home: Option<&str>) -> Option<String> {
    let content = content.trim();
    let path = match content.strip_prefix("//") {
        Some(rest) => format!("/{rest}"),
        None => {
            let rest = content.strip_prefix("~/")?;
            format!("{}/{rest}", home?.trim_end_matches('/'))
        }
    };
    // Up to the first wildcard, without its last part when one is there.
    let cut = path.find(['*', '?', '[', '{']).unwrap_or(path.len());
    let head = path[..cut].trim_end_matches('/');
    let dir = if cut < path.len() {
        head.to_string()
    } else {
        path.trim_end_matches('/').to_string()
    };
    (!dir.is_empty()).then_some(dir)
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

/// Whether a request's card offers no Always choice, whatever Claude Code
/// suggests: a mark with tone danger (code downloaded and run, words other
/// people wrote…) or a shell command that deletes or overwrites (D117).
/// Allow once and Deny stay.
pub fn no_always(kind: &str, risk: &Value) -> bool {
    risk["marks"].as_array().is_some_and(|marks| {
        marks
            .iter()
            .any(|m| m["tone"] == "danger" || (kind == "shell" && m["mark"] == "destructive"))
    })
}

/// The risk marks of a request (contract §1.4).
pub fn marks(req: &Request, place: &Place, exists: bool, plain: &str) -> Vec<Value> {
    let project = place.project_name();
    let ctx = place.label_ctx();
    let (kind, _) = kind(req, exists);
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
            if runs_downloaded_code(&command) {
                out.push(mark(
                    "network",
                    "danger",
                    "Runs code downloaded from the internet.".into(),
                ));
            } else if let Some(host) = network_host(&command) {
                let text = if host.is_empty() {
                    "Reaches the internet.".to_string()
                } else {
                    format!("Reaches {} on the internet.", clip(&host, 80))
                };
                out.push(mark("network", "caution", text));
            }
            // A command Claude Code sees reaching outside the project asks
            // to add that folder, or suggests a file rule there
            // (`Read(//abs/folder/**)`, seen on 2.1.346 for `cd <folder> && …`).
            let dirs = req
                .suggestions
                .iter()
                .filter(|s| s["type"] == "addDirectories")
                .flat_map(|s| s["directories"].as_array().cloned().unwrap_or_default())
                .filter_map(|d| d.as_str().map(str::to_string));
            let rule_dirs = req
                .suggestions
                .iter()
                .filter(|s| s["type"] == "addRules")
                .flat_map(|s| s["rules"].as_array().cloned().unwrap_or_default())
                .filter(|r| {
                    matches!(
                        r["toolName"].as_str(),
                        Some("Read" | "Edit" | "Write" | "Glob" | "Grep" | "NotebookEdit")
                    )
                })
                .filter_map(|r| rule_path(r["ruleContent"].as_str()?, place.home.as_deref()));
            if let Some(dir) = dirs.chain(rule_dirs).find(|d| place.outside(d)) {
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
            let url = req.address();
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
            let rest = req.tool.strip_prefix("mcp__").unwrap_or(&req.tool);
            let (server, tool) = rest.split_once("__").unwrap_or(("", rest));
            let words = tool_words(tool);
            let reads = words
                .first()
                .is_some_and(|w| READ_VERBS.contains(&w.as_str()));
            let writes = words.iter().any(|w| {
                WRITE_VERBS.contains(&w.as_str()) && !(reads && NOUN_VERBS.contains(&w.as_str()))
            });
            let (lower, server) = (tool.to_lowercase(), server.to_lowercase());
            let others = place.others_content.iter().any(|p| {
                let p = p.to_lowercase();
                !p.is_empty() && (lower.contains(&p) || server.contains(&p))
            });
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
            }
            // A read of other people's words, also one that changes something.
            if others && (reads || !writes) {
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

/// A suggestion the session choice may echo. Of the modes, only "accept
/// edits": a choice never switches Claude Code to another mode (`plan`,
/// `bypassPermissions`, `dontAsk`) behind the person's back.
fn session_kind(s: &Value) -> bool {
    match s["type"].as_str() {
        Some("addRules") => s["behavior"] == "allow" && s["rules"].is_array(),
        Some("setMode") => s["mode"] == "acceptEdits",
        Some("addDirectories") => s["directories"].is_array(),
        _ => false,
    }
}

/// The suggestions the session choice echoes, as they are offered.
pub fn session_entries(suggestions: &[Value]) -> Vec<Value> {
    suggestions
        .iter()
        .filter(|s| session_kind(s))
        .cloned()
        .collect()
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
    let session: Vec<Value> = session_entries(&req.suggestions)
        .iter()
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
        // The edit mode alone; with a folder or a rule it allows more, and
        // the label says both.
        let is_edits = |u: &Value| u["type"] == "setMode" && u["mode"] == "acceptEdits";
        let label = if session.iter().all(is_edits) {
            ALL_EDITS_SESSION
        } else if session.iter().any(is_edits) {
            THIS_AND_EDITS_SESSION
        } else {
            ALWAYS_SESSION
        };
        out.push(json!({ "id": "always_session", "label": label, "kind": "allow_always", "scope": "session", "rule": rule(&session) }));
    }
    if !project.is_empty() {
        out.push(json!({ "id": "always_project", "label": ALWAYS_PROJECT, "kind": "allow_always", "scope": "project", "rule": rule(&project) }));
    }
    out.extend(req.here.clone());
    out.push(json!({ "id": "deny", "label": DENY, "kind": "deny" }));
    out
}

fn size(value: &Value) -> usize {
    value.to_string().len()
}

/// `value`'s text cut to `max` bytes with "…", when it is longer.
fn clip_text(value: &mut Value, max: usize) {
    if let Value::String(text) = value
        && text.len() > max
    {
        let (head, _) = cut(text, max.saturating_sub(3));
        *text = format!("{head}…");
    }
}

/// Cuts the object until it fits [`MAX_BYTES`], the whole of it: at each
/// step (1 KiB, 256 and 80 bytes a text) the plain line, the marks' texts,
/// the rules' texts and readings, the project folder, then the details
/// (cut texts and lists, marked `truncated` with `bytes_total`). What a
/// choice sends (`rule.update`, `rule.updates`) is never cut: when only
/// that is left too big, the duplicate `rule.update` goes, then the
/// details, then the Always choices (`always: none`).
fn fit(mut perm: Value) -> Value {
    let total = size(&perm);
    if total <= MAX_BYTES {
        return perm;
    }
    for (text_max, list_max) in [(1024usize, 24usize), (256, 8), (80, 3)] {
        clip_text(&mut perm["plain"], text_max.min(PLAIN_BYTES));
        if let Some(marks) = perm["risk"]["marks"].as_array_mut() {
            marks
                .iter_mut()
                .for_each(|m| clip_text(&mut m["text"], text_max));
        }
        if let Some(choices) = perm["choices"].as_array_mut() {
            for c in choices.iter_mut().filter(|c| c["rule"].is_object()) {
                clip_text(&mut c["rule"]["text"], text_max);
                clip_text(&mut c["rule"]["plain"], text_max);
            }
        }
        clip_text(&mut perm["project"]["folder"], text_max);
        if let Some(details) = perm.get_mut("details") {
            shrink(details, text_max, list_max);
            details["truncated"] = json!(true);
            details["bytes_total"] = json!(total);
        }
        if size(&perm) <= MAX_BYTES {
            return perm;
        }
    }
    if let Some(choices) = perm["choices"].as_array_mut() {
        for c in choices
            .iter_mut()
            .filter(|c| c["rule"]["updates"].is_array())
        {
            if let Some(rule) = c["rule"].as_object_mut() {
                rule.remove("update");
            }
        }
    }
    if size(&perm) <= MAX_BYTES {
        return perm;
    }
    perm["details"] = json!({ "truncated": true, "bytes_total": total });
    if size(&perm) <= MAX_BYTES {
        return perm;
    }
    if let Some(choices) = perm["choices"].as_array_mut() {
        choices.retain(|c| c["kind"] != "allow_always");
    }
    perm["always"] = json!("none");
    perm
}

/// The most bytes the plain line takes ([`labels::PLAIN_MAX`] characters).
const PLAIN_BYTES: usize = labels::PLAIN_MAX * 4;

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
    let (kind, kind_label) = kind(req, exists);
    let risk = risk(marks(req, place, exists, &plain));
    let mut choices = choices(req, place);
    if no_always(kind, &risk) {
        choices.retain(|c| c["kind"] != "allow_always");
    }
    let always = if choices.iter().any(|c| c["scope"] == "project") {
        "available"
    } else if choices.iter().any(|c| c["scope"] == "session") {
        "session_only"
    } else {
        "none"
    };
    let mut details = details(req, place, exists);
    // What the card shows of the tool's input reads as it runs (D115).
    labels::sanitize_value(&mut details, true);
    for c in choices.iter_mut().filter(|c| c["rule"].is_object()) {
        labels::sanitize_value(&mut c["rule"]["text"], false);
        labels::sanitize_value(&mut c["rule"]["plain"], false);
    }
    let mut subagent = req.subagent.clone().unwrap_or(Value::Null);
    labels::sanitize_value(&mut subagent["name"], false);
    if subagent["name"].is_null() {
        subagent = req.subagent.clone().unwrap_or(Value::Null);
    }
    fit(json!({
        "v": VERSION,
        "kind": kind,
        "kind_label": labels::sanitize(&kind_label, false),
        "tool": req.tool,
        "plain": plain,
        "details": details,
        "risk": risk,
        "choices": choices,
        "always": always,
        "subagent": subagent,
        "project": {
            "folder": labels::sanitize(&place.cwd, false),
            "name": labels::sanitize(&project, false),
        },
        "host": labels::sanitize(&place.host, false),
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

/// The option label of the card `request` that `words` name exactly (any
/// case, a final period or spaces aside).
fn label_named(request: &Value, words: &str) -> Option<String> {
    let bare = words
        .trim()
        .trim_end_matches(['.', '!'])
        .trim()
        .to_lowercase();
    let labels = request["permission"]["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(
            request["questions"][0]["options"]
                .as_array()
                .into_iter()
                .flatten(),
        )
        .filter_map(|c| c["label"].as_str());
    labels
        .into_iter()
        .find(|l| l.to_lowercase() == bare)
        .map(str::to_string)
}

/// The person's decision for the card `request` from its answer (contract
/// §4): the chosen label through `permission.choices`, else the v1 labels;
/// words alone choose an option only when they are its label exactly (any
/// case); a dismissed card, any other label or other words deny (the words
/// as the note). An Always label the request no longer offers (a new
/// request after a restart) allows once.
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
    let chosen = crate::cli::ask::chosen(answer);
    let named = chosen
        .is_none()
        .then(|| note().and_then(|w| label_named(request, &w)))
        .flatten();
    let Some(label) = chosen.or(named.as_deref()) else {
        // Words that are no option's label ("yes", "go ahead"): a denial,
        // the words its note (D82).
        return Decision::Deny { message: note() };
    };
    let note = || {
        // The words that named the option are not a note.
        if named.is_some() { None } else { note() }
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
        _ if [
            ALWAYS_SESSION,
            ALL_EDITS_SESSION,
            THIS_AND_EDITS_SESSION,
            ALWAYS_PROJECT,
        ]
        .contains(&label) =>
        {
            Decision::AllowOnce
        }
        _ => Decision::Deny { message: note() },
    }
}

/// Whether the person chose the harness's own "always" ([`Request::here`]) on
/// the card `request`: for Claude Code it allows the call once ([`decide`]).
pub fn chose_here(request: &Value, answer: &Value) -> bool {
    let chosen = crate::cli::ask::chosen(answer).filter(|_| answer["dismissed"] != true);
    let choices = request["permission"]["choices"].as_array();
    choices.into_iter().flatten().any(|c| {
        c["kind"] == "allow_always"
            && c["rule"]["updates"].is_null()
            && c["label"].as_str() == chosen
    })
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
