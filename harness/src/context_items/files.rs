//! `harness::context-items` `files` (chat-ux W2.1): what the conversation and
//! its subagents read, created, edited, deleted or moved, newest first.
//!
//! A file counts from a call whose result is not an error: `coder::read-file`
//! (read), `coder::create-file` (created), `coder::update-file` (edited),
//! `coder::delete-file` (deleted), `coder::move` / `coder::move-file` (moved)
//! and the host writes `shell::fs::write` / `fs::write` (edited), and the
//! tools of an agent another worker runs (acp-client's `agent::read`,
//! `agent::edit`, `agent::delete` and `agent::move`, by ACP's kinds). The
//! result's own rows win over the call's arguments when it has them: they
//! carry the canonical path, per-entry success, the change id and the
//! file's `mtime`. `shell::turns::list` adds what the shell's turn log saw
//! (a change made by `shell::exec`, say) and who made it.
//!
//! The same extraction feeds the read ledger ([`crate::file_ledger`]).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::deps::Deps;

/// Rows sent; the rest are counted in `truncated.files`.
pub const MAX_FILES: usize = 200;
/// Change diffs read per call (the newest first).
const CHANGE_READS: usize = 50;
/// The most one call waits for change diffs.
const CHANGE_BUDGET: Duration = Duration::from_secs(3);
/// Change readings kept in memory (the most recently learnt).
const CHANGE_CACHE: usize = 10_000;
/// The most one call waits for the shell's turn log.
const TURNS_BUDGET: Duration = Duration::from_secs(3);
/// Cells of the line LCS before the count falls back to whole-block
/// replacement (a 2000 × 2000 line change).
const LCS_CELLS: usize = 4_000_000;

pub const CHANGE_DIFF_ID: &str = "coder::change-diff";
pub const SHELL_TURNS_LIST_ID: &str = "shell::turns::list";

// ── wire shapes ──

/// A subagent that touched a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileBy {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The conversation that changed a file the agent had read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedBy {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FileItem {
    /// Absolute path on the engine's computer.
    pub path: String,
    /// `path` relative to the conversation's folder, when inside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rel_path: Option<String>,
    /// `read`, `created`, `edited`, `deleted` or `moved`: distinct, in the
    /// order first seen.
    pub actions: Vec<String>,
    /// The subagents that touched it (empty when only this conversation did).
    pub by: Vec<FileBy>,
    /// This conversation itself touched it.
    pub own: bool,
    /// The newest entry of this conversation that touched it (for a file
    /// only a subagent touched: the subagent's result in this conversation).
    pub entry_id: String,
    pub last_at_ms: i64,
    /// When it was last read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at_ms: Option<i64>,
    /// Calls that touched it.
    pub count: u32,
    /// Lines added and removed by the edits and creations, when every one
    /// of their changes is still in the ide's journal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// For a moved file: where it came from (the newest move).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// It changed since the agent last read it ([`crate::file_ledger`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale: Option<bool>,
    /// Who changed it, when another conversation of this harness did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_by: Option<ChangedBy>,
}

// ── what a call touched (pure) ──

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Read,
    Created,
    Edited,
    Deleted,
    Moved,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Read => "read",
            Action::Created => "created",
            Action::Edited => "edited",
            Action::Deleted => "deleted",
            Action::Moved => "moved",
        }
    }

    pub fn writes(self) -> bool {
        self != Action::Read
    }
}

/// The file functions, by what their files become.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileFunction {
    Read,
    Create,
    Update,
    Delete,
    Move,
    HostWrite,
    /// A tool of an ACP agent, which says only the kind of what it did.
    Agent(Action),
}

pub fn file_function(function_id: &str) -> Option<FileFunction> {
    Some(match function_id {
        "coder::read-file" => FileFunction::Read,
        "coder::create-file" => FileFunction::Create,
        "coder::update-file" => FileFunction::Update,
        "coder::delete-file" => FileFunction::Delete,
        // The ide registers `coder::move`; the contract names `move-file`.
        "coder::move" | "coder::move-file" => FileFunction::Move,
        "shell::fs::write" | "fs::write" => FileFunction::HostWrite,
        "agent::read" => FileFunction::Agent(Action::Read),
        "agent::edit" => FileFunction::Agent(Action::Edited),
        "agent::delete" => FileFunction::Agent(Action::Deleted),
        "agent::move" => FileFunction::Agent(Action::Moved),
        _ => return None,
    })
}

/// One file a call touched.
#[derive(Debug, Clone, PartialEq)]
pub struct Touch {
    pub path: String,
    pub action: Action,
    pub from: Option<String>,
    /// The ide's change id (`coder::change-diff`), for a create or an edit.
    pub change_id: Option<String>,
    /// The file's mtime in ms, for a read whose result carries it.
    pub mtime_ms: Option<i64>,
}

impl Touch {
    fn new(path: &str, action: Action) -> Self {
        Self {
            path: path.to_string(),
            action,
            from: None,
            change_id: None,
            mtime_ms: None,
        }
    }
}

fn str_at<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// The input of an ACP agent's tool is the agent's own: these are the names
/// agents give the file, without case and underscores (`filePath`,
/// `file_path`, `AbsolutePath`, `TargetFile`).
const AGENT_PATH_KEYS: [&str; 5] = [
    "filepath",
    "path",
    "absolutepath",
    "targetfile",
    "notebookpath",
];

/// The files an ACP agent's call names: ACP's own `locations`, else the path
/// in the tool's input (OpenCode sends its locations empty).
fn agent_touches(action: Action, args: &Value) -> Vec<Touch> {
    let mut paths: Vec<&str> = Vec::new();
    let locations = args.get("locations").and_then(Value::as_array);
    for location in locations.into_iter().flatten() {
        if let Some(path) = str_at(location, "path")
            && !paths.contains(&path)
        {
            paths.push(path);
        }
    }
    if action == Action::Moved {
        // Where it went is the last one.
        let Some(to) = paths.pop() else {
            return Vec::new();
        };
        return vec![Touch {
            from: paths.first().map(|from| from.to_string()),
            ..Touch::new(to, action)
        }];
    }
    if paths.is_empty()
        && let Some(input) = args.get("input").and_then(Value::as_object)
    {
        let path = input.iter().find_map(|(key, value)| {
            let key = key.replace('_', "").to_ascii_lowercase();
            let named = AGENT_PATH_KEYS.contains(&key.as_str());
            value.as_str().filter(|path| named && !path.is_empty())
        });
        paths.extend(path);
    }
    paths
        .into_iter()
        .map(|path| Touch::new(path, action))
        .collect()
}

/// The files the text of an ACP edit's result says it changed: acp-client
/// writes one `Edited <path>` line per diff, which some agents send without
/// naming the file anywhere else.
pub fn edited_in(text: &str) -> Vec<Touch> {
    text.lines()
        .filter_map(|line| line.strip_prefix("Edited "))
        .filter(|path| path.starts_with('/'))
        .map(|path| Touch::new(path, Action::Edited))
        .collect()
}

/// The files a call names in its arguments (contents never kept). A
/// `stat: true` read is a metadata probe, not a read.
pub fn arg_touches(function: FileFunction, args: &Value) -> Vec<Touch> {
    let files = || {
        args.get("files")
            .and_then(Value::as_array)
            .map(|files| files.iter().collect::<Vec<_>>())
            .unwrap_or_default()
    };
    match function {
        FileFunction::Read => {
            let mut out = Vec::new();
            if let Some(path) = str_at(args, "path")
                && args.get("stat").and_then(Value::as_bool) != Some(true)
            {
                out.push(Touch::new(path, Action::Read));
            }
            for entry in args
                .get("paths")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                match entry {
                    Value::String(path) if !path.is_empty() => {
                        out.push(Touch::new(path, Action::Read))
                    }
                    Value::Object(_)
                        if entry.get("stat").and_then(Value::as_bool) != Some(true) =>
                    {
                        if let Some(path) = str_at(entry, "path") {
                            out.push(Touch::new(path, Action::Read));
                        }
                    }
                    _ => {}
                }
            }
            out
        }
        FileFunction::Create | FileFunction::Update => {
            let action = if function == FileFunction::Create {
                Action::Created
            } else {
                Action::Edited
            };
            files()
                .into_iter()
                .filter_map(|file| str_at(file, "path"))
                .map(|path| Touch::new(path, action))
                .collect()
        }
        FileFunction::Delete => {
            let mut out: Vec<Touch> = args
                .get("paths")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|path| !path.is_empty())
                .map(|path| Touch::new(path, Action::Deleted))
                .collect();
            if let Some(path) = str_at(args, "path") {
                out.push(Touch::new(path, Action::Deleted));
            }
            out
        }
        FileFunction::Move => {
            let mut moves = files();
            if args.get("to").is_some() {
                moves.push(args);
            }
            moves
                .into_iter()
                .filter_map(|file| {
                    let to = str_at(file, "to")?;
                    Some(Touch {
                        from: str_at(file, "from").map(str::to_string),
                        ..Touch::new(to, Action::Moved)
                    })
                })
                .collect()
        }
        FileFunction::HostWrite => {
            let mut entries = files();
            if entries.is_empty() {
                entries.push(args);
            }
            entries
                .into_iter()
                .filter_map(|entry| str_at(entry, "path"))
                .map(|path| Touch::new(path, Action::Edited))
                .collect()
        }
        FileFunction::Agent(action) => agent_touches(action, args),
    }
}

/// The files a successful result reports, when its `details` carry the
/// ide's own rows (`results[]`, or a single read's `path`): `None` when they
/// do not (a capped result, a host write), and the arguments answer.
fn result_touches(function: FileFunction, details: &Value) -> Option<Vec<Touch>> {
    let ok = |row: &Value| row.get("success").and_then(Value::as_bool) != Some(false);
    let mtime = |row: &Value| {
        row.get("mtime")
            .and_then(Value::as_i64)
            .map(|s| s.saturating_mul(1000))
    };
    let rows = details.get("results").and_then(Value::as_array);
    match function {
        FileFunction::Read => {
            if let Some(rows) = rows {
                // A stat probe returns no `content`: metadata, not a read.
                return Some(
                    rows.iter()
                        .filter(|row| ok(row) && row.get("content").is_some_and(Value::is_string))
                        .filter_map(|row| {
                            Some(Touch {
                                mtime_ms: mtime(row),
                                ..Touch::new(str_at(row, "path")?, Action::Read)
                            })
                        })
                        .collect(),
                );
            }
            let path = str_at(details, "path")?;
            Some(if details.get("content").is_some_and(Value::is_string) {
                vec![Touch {
                    mtime_ms: mtime(details),
                    ..Touch::new(path, Action::Read)
                }]
            } else {
                Vec::new()
            })
        }
        FileFunction::Create | FileFunction::Update | FileFunction::Delete => {
            let action = match function {
                FileFunction::Create => Action::Created,
                FileFunction::Update => Action::Edited,
                _ => Action::Deleted,
            };
            Some(
                rows?
                    .iter()
                    .filter(|row| {
                        ok(row) && row.get("removed").and_then(Value::as_bool) != Some(false)
                    })
                    .filter_map(|row| {
                        Some(Touch {
                            change_id: str_at(row, "change_id").map(str::to_string),
                            ..Touch::new(str_at(row, "path")?, action)
                        })
                    })
                    .collect(),
            )
        }
        FileFunction::Move => Some(
            rows?
                .iter()
                .filter(|row| ok(row) && row.get("moved").and_then(Value::as_bool) != Some(false))
                .filter_map(|row| {
                    Some(Touch {
                        from: str_at(row, "from").map(str::to_string),
                        ..Touch::new(str_at(row, "to")?, Action::Moved)
                    })
                })
                .collect(),
        ),
        FileFunction::HostWrite | FileFunction::Agent(_) => None,
    }
}

/// The files a finished call touched: none for an error; the result's rows
/// when it has them, else `from_args`.
pub fn touches(
    function: FileFunction,
    from_args: &[Touch],
    details: &Value,
    is_error: bool,
) -> Vec<Touch> {
    if is_error {
        return Vec::new();
    }
    result_touches(function, details).unwrap_or_else(|| from_args.to_vec())
}

/// `path` with empty and `.` components dropped and each `..` folded into
/// the component before it, as text (symlinks are not resolved): one file,
/// one key. A `..` above `/` stays at `/`; one above the start of a relative
/// path is kept. An empty path stays empty.
pub fn normalize(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let rooted = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => match parts.last() {
                Some(&last) if last != ".." => {
                    parts.pop();
                }
                _ if rooted => {}
                _ => parts.push(".."),
            },
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if rooted {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

/// `path` made absolute against the conversation's folder, normalized.
pub fn absolute(path: &str, root: Option<&str>) -> String {
    match root {
        Some(root) if !path.starts_with('/') && !root.is_empty() && !path.is_empty() => {
            normalize(&format!("{root}/{path}"))
        }
        _ => normalize(path),
    }
}

/// `path` relative to `root`, when inside it (both normalized); `None` for
/// the folder itself and for a path outside it.
pub fn relative(path: &str, root: Option<&str>) -> Option<String> {
    let root = normalize(root.filter(|r| !r.is_empty())?);
    let path = normalize(path);
    let rest = if root == "/" {
        path.strip_prefix('/')?
    } else {
        path.strip_prefix(root.as_str())?.strip_prefix('/')?
    };
    (!rest.is_empty() && !rest.split('/').any(|part| part == "..")).then(|| rest.to_string())
}

// ── line counts (pure) ──

/// Lines added and removed between two texts: the common prefix and suffix
/// set aside, then the longest common subsequence of what is left (a block
/// past [`LCS_CELLS`] counts as replaced whole).
pub fn line_counts(old: &str, new: &str) -> (u32, u32) {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[prefix..], &b[prefix..]);
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a, b) = (&a[..a.len() - suffix], &b[..b.len() - suffix]);
    let common = if a.is_empty() || b.is_empty() || a.len().saturating_mul(b.len()) > LCS_CELLS {
        0
    } else {
        lcs(a, b)
    };
    (
        u32::try_from(b.len() - common).unwrap_or(u32::MAX),
        u32::try_from(a.len() - common).unwrap_or(u32::MAX),
    )
}

fn lcs(a: &[&str], b: &[&str]) -> usize {
    let mut row = vec![0usize; b.len() + 1];
    for x in a {
        let mut diagonal = 0;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if x == y {
                diagonal + 1
            } else {
                above.max(row[j])
            };
            diagonal = above;
        }
    }
    row[b.len()]
}

// ── the rows (pure) ──

/// One touch, where it happened.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub touch: Touch,
    pub at_ms: i64,
    /// The entry of this conversation it points to.
    pub entry_id: String,
    /// `None`: this conversation; else the subagent.
    pub by: Option<FileBy>,
}

/// One file the shell's turn log names.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnFile {
    pub path: String,
    pub action: Action,
    pub by: Option<FileBy>,
    pub at_ms: i64,
    pub entry_id: String,
}

/// What the read ledger says of the files that changed since they were read.
pub type StalePaths = HashMap<String, Option<ChangedBy>>;

/// A change's line counts: `None` inside when the ide no longer has it.
pub type ChangeCounts = HashMap<String, Option<(u32, u32)>>;

/// The rows being built, by absolute path.
struct Rows<'a> {
    root: Option<&'a str>,
    out: Vec<FileItem>,
    at: HashMap<String, usize>,
    /// Per row: its change ids, and whether the transcript names it.
    changes: Vec<Vec<String>>,
    in_transcript: Vec<bool>,
}

impl<'a> Rows<'a> {
    fn new(root: Option<&'a str>) -> Self {
        Self {
            root,
            out: Vec::new(),
            at: HashMap::new(),
            changes: Vec::new(),
            in_transcript: Vec::new(),
        }
    }

    /// The index of `path`'s row, made when new.
    fn row(&mut self, path: &str, entry_id: &str, at_ms: i64) -> usize {
        let path = absolute(path, self.root);
        self.row_at(path, entry_id, at_ms)
    }

    /// [`Rows::row`] of a path already absolute.
    fn row_at(&mut self, path: String, entry_id: &str, at_ms: i64) -> usize {
        if let Some(&index) = self.at.get(&path) {
            return index;
        }
        self.at.insert(path.clone(), self.out.len());
        self.out.push(FileItem {
            rel_path: relative(&path, self.root),
            path,
            actions: Vec::new(),
            by: Vec::new(),
            own: false,
            entry_id: entry_id.to_string(),
            last_at_ms: at_ms,
            read_at_ms: None,
            count: 0,
            added: None,
            removed: None,
            from: None,
            stale: None,
            changed_by: None,
        });
        self.changes.push(Vec::new());
        self.in_transcript.push(false);
        self.out.len() - 1
    }
}

fn add_action(row: &mut FileItem, action: Action) {
    if !row.actions.iter().any(|a| a == action.as_str()) {
        row.actions.push(action.as_str().to_string());
    }
}

fn add_by(row: &mut FileItem, by: Option<&FileBy>) {
    match by {
        None => row.own = true,
        Some(by) => {
            if !row.by.iter().any(|b| b.session_id == by.session_id) {
                row.by.push(by.clone());
            }
        }
    }
}

/// The rows to send, newest first and [`MAX_FILES`] at most, each with the
/// change ids its line counts need, and the number of rows left out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub rows: Vec<FileItem>,
    /// Per row of `rows`: its change ids, oldest first.
    pub changes: Vec<Vec<String>>,
    pub left: Option<u32>,
}

/// What is known of a change's counts: `None` not read yet, `Some(None)`
/// lost from the ide's journal, `Some(Some(counts))`.
pub type Known = Option<Option<(u32, u32)>>;

impl Table {
    /// The change ids the rows still need, newest row first and newest
    /// change first. A row with a change already known lost needs none: its
    /// counts stay absent whatever the others say.
    pub fn missing_changes(&self, known: impl Fn(&str) -> Known) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for ids in &self.changes {
            if ids.iter().any(|id| known(id) == Some(None)) {
                continue;
            }
            for id in ids.iter().rev() {
                if known(id).is_none() && seen.insert(id.as_str()) {
                    out.push(id.clone());
                }
            }
        }
        out
    }

    /// `added` / `removed` of each row whose changes are all counted.
    pub fn fill_counts(&mut self, known: impl Fn(&str) -> Known) {
        for (row, ids) in self.rows.iter_mut().zip(&self.changes) {
            if ids.is_empty() {
                continue;
            }
            let counts: Option<Vec<(u32, u32)>> =
                ids.iter().map(|id| known(id).flatten()).collect();
            if let Some(counts) = counts {
                row.added = Some(counts.iter().map(|c| c.0).fold(0, u32::saturating_add));
                row.removed = Some(counts.iter().map(|c| c.1).fold(0, u32::saturating_add));
            }
        }
    }
}

/// The table from the hits (any order), the shell's turn log and the stale
/// paths: newest first, [`MAX_FILES`] at most, with the number left out.
/// The line counts come after ([`Table::fill_counts`]), for the rows sent
/// only.
pub fn table(
    mut hits: Vec<Hit>,
    turn_files: &[TurnFile],
    root: Option<&str>,
    stale: &StalePaths,
) -> Table {
    hits.sort_by_key(|hit| hit.at_ms);
    let mut rows = Rows::new(root);
    for hit in &hits {
        let index = rows.row(&hit.touch.path, &hit.entry_id, hit.at_ms);
        let row = &mut rows.out[index];
        add_action(row, hit.touch.action);
        add_by(row, hit.by.as_ref());
        row.count = row.count.saturating_add(1);
        row.last_at_ms = hit.at_ms;
        row.entry_id.clone_from(&hit.entry_id);
        if hit.touch.action == Action::Read {
            row.read_at_ms = Some(hit.at_ms);
        }
        if let Some(from) = &hit.touch.from {
            row.from = Some(absolute(from, root));
        }
        if let Some(change) = &hit.touch.change_id {
            rows.changes[index].push(change.clone());
        }
        rows.in_transcript[index] = true;
    }
    finish(rows, turn_files, stale)
}

/// The shell's turn log into the rows, then the rows newest first,
/// [`MAX_FILES`] at most, the stale paths marked.
fn finish(mut rows: Rows<'_>, turn_files: &[TurnFile], stale: &StalePaths) -> Table {
    // The shell's turn log adds actions and authors; a file only it saw (a
    // change `shell::exec` made, say) becomes a row of its own, counting the
    // turns that name it.
    for file in turn_files {
        let index = rows.row(&file.path, &file.entry_id, file.at_ms);
        let only_logged = !rows.in_transcript[index];
        let row = &mut rows.out[index];
        add_action(row, file.action);
        add_by(row, file.by.as_ref());
        if only_logged {
            row.count = row.count.saturating_add(1);
            if file.at_ms >= row.last_at_ms {
                row.last_at_ms = file.at_ms;
                row.entry_id.clone_from(&file.entry_id);
            }
        }
    }
    let Rows { out, changes, .. } = rows;
    let mut paired: Vec<(FileItem, Vec<String>)> = out.into_iter().zip(changes).collect();
    paired.sort_by_key(|(row, _)| std::cmp::Reverse(row.last_at_ms));
    let rest = paired.len().saturating_sub(MAX_FILES);
    paired.truncate(MAX_FILES);
    let (mut rows, changes): (Vec<FileItem>, Vec<Vec<String>>) = paired.into_iter().unzip();
    for row in &mut rows {
        if let Some(changed_by) = stale.get(&row.path) {
            row.stale = Some(true);
            row.changed_by.clone_from(changed_by);
        }
    }
    Table {
        rows,
        changes,
        left: (rest > 0).then(|| u32::try_from(rest).unwrap_or(u32::MAX)),
    }
}

/// The rows with the counts known by now, and the number left out: the
/// hits grouped by session into [`SessionFiles`] and merged as calls merge
/// them ([`table_of`]); in tests, checked against [`table`].
pub fn rows(
    hits: Vec<Hit>,
    turn_files: &[TurnFile],
    root: Option<&str>,
    counts: &ChangeCounts,
    stale: &StalePaths,
) -> (Vec<FileItem>, Option<u32>) {
    let mut groups: Vec<(Option<FileBy>, Vec<&Hit>)> = Vec::new();
    for hit in &hits {
        let session = hit.by.as_ref().map(|by| by.session_id.as_str());
        match groups
            .iter_mut()
            .find(|(by, _)| by.as_ref().map(|by| by.session_id.as_str()) == session)
        {
            Some((_, group)) => group.push(hit),
            None => groups.push((hit.by.clone(), vec![hit])),
        }
    }
    let summaries: Vec<SessionFiles> = groups
        .iter()
        .map(|(_, group)| {
            SessionFiles::from_touches(
                group
                    .iter()
                    .map(|hit| (hit.at_ms, &hit.touch, hit.entry_id.as_str())),
            )
        })
        .collect();
    let sources: Vec<Source<'_>> = groups
        .iter()
        .zip(&summaries)
        .map(|((by, _), files)| Source {
            files,
            by: by.as_ref(),
            link: None,
        })
        .collect();
    let mut merged = table_of(&sources, turn_files, root, stale);
    #[cfg(test)]
    assert_eq!(
        merged,
        table(hits.clone(), turn_files, root, stale),
        "the per-session merge and the hit by hit table agree"
    );
    merged.fill_counts(|id| counts.get(id).copied());
    (merged.rows, merged.left)
}

// ── per-session summaries ──

/// A touch's place in its session: its time, then its order in the
/// transcript.
pub type Seq = (i64, u32);
/// A touch's place among the sessions merged: time, session, order (the
/// order a stable sort by time of every session's touches, this
/// conversation's first, gives).
type Key = (i64, usize, u32);

fn key(seq: Seq, source: usize) -> Key {
    (seq.0, source, seq.1)
}

/// What one session did to one path, as its transcript names it.
#[derive(Debug, Clone, PartialEq)]
pub struct PathTouches {
    pub path: String,
    pub first: Seq,
    pub last: Seq,
    /// The entry of the last touch.
    pub last_entry_id: String,
    /// Each action, at its first touch.
    pub actions: Vec<(Action, Seq)>,
    pub count: u32,
    /// The last read.
    pub read: Option<Seq>,
    /// The newest move's source.
    pub from: Option<(Seq, String)>,
    /// The change ids, in order.
    pub changes: Vec<(Seq, String)>,
}

/// What one session's transcript did to files, path by path in the order
/// first touched. A call merges these ([`table_of`]) instead of every touch
/// again: an index builds its own once after each change.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionFiles {
    pub paths: Vec<PathTouches>,
}

impl SessionFiles {
    /// From a session's touches in transcript order: `(at_ms, touch,
    /// entry_id)`.
    pub fn from_touches<'a>(touches: impl IntoIterator<Item = (i64, &'a Touch, &'a str)>) -> Self {
        let mut ordered: Vec<(Seq, &Touch, &str)> = touches
            .into_iter()
            .enumerate()
            .map(|(order, (at_ms, touch, entry_id))| {
                (
                    (at_ms, u32::try_from(order).unwrap_or(u32::MAX)),
                    touch,
                    entry_id,
                )
            })
            .collect();
        ordered.sort_by_key(|(seq, ..)| *seq);
        let mut at: HashMap<&str, usize> = HashMap::new();
        let mut paths: Vec<PathTouches> = Vec::new();
        for (seq, touch, entry_id) in ordered {
            let index = *at.entry(touch.path.as_str()).or_insert_with(|| {
                paths.push(PathTouches {
                    path: touch.path.clone(),
                    first: seq,
                    last: seq,
                    last_entry_id: String::new(),
                    actions: Vec::new(),
                    count: 0,
                    read: None,
                    from: None,
                    changes: Vec::new(),
                });
                paths.len() - 1
            });
            let path = &mut paths[index];
            path.last = seq;
            entry_id.clone_into(&mut path.last_entry_id);
            if !path
                .actions
                .iter()
                .any(|(action, _)| *action == touch.action)
            {
                path.actions.push((touch.action, seq));
            }
            path.count = path.count.saturating_add(1);
            if touch.action == Action::Read {
                path.read = Some(seq);
            }
            if let Some(from) = &touch.from {
                path.from = Some((seq, from.clone()));
            }
            if let Some(change) = &touch.change_id {
                path.changes.push((seq, change.clone()));
            }
        }
        Self { paths }
    }
}

/// One session's files for [`table_of`]: this conversation's (`by` `None`),
/// or a subagent's, whose rows point at `link` (its spawn's result in this
/// conversation) when given.
pub struct Source<'a> {
    pub files: &'a SessionFiles,
    pub by: Option<&'a FileBy>,
    pub link: Option<&'a str>,
}

/// One path across the sessions.
struct Merged<'a> {
    first: Key,
    last: Key,
    entry_id: &'a str,
    actions: Vec<(Action, Key)>,
    by: Vec<(Key, &'a FileBy)>,
    own: bool,
    count: u32,
    read: Option<Key>,
    from: Option<(Key, &'a str)>,
    changes: Vec<(Key, &'a str)>,
}

/// [`table`] from the sessions' summaries, this conversation's first: the
/// same rows, in the same order, at the cost of the paths each session
/// touched rather than every touch.
pub fn table_of(
    sources: &[Source<'_>],
    turn_files: &[TurnFile],
    root: Option<&str>,
    stale: &StalePaths,
) -> Table {
    let mut merged: Vec<(String, Merged<'_>)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for (source_index, source) in sources.iter().enumerate() {
        for path in &source.files.paths {
            let first = key(path.first, source_index);
            let last = key(path.last, source_index);
            let entry_id = source.link.unwrap_or(&path.last_entry_id);
            let absolute_path = absolute(&path.path, root);
            let index = match at.get(&absolute_path) {
                Some(&index) => index,
                None => {
                    at.insert(absolute_path.clone(), merged.len());
                    merged.push((
                        absolute_path,
                        Merged {
                            first,
                            last,
                            entry_id,
                            actions: Vec::new(),
                            by: Vec::new(),
                            own: false,
                            count: 0,
                            read: None,
                            from: None,
                            changes: Vec::new(),
                        },
                    ));
                    merged.len() - 1
                }
            };
            let row = &mut merged[index].1;
            row.first = row.first.min(first);
            if last >= row.last {
                row.last = last;
                row.entry_id = entry_id;
            }
            for (action, seq) in &path.actions {
                let at_key = key(*seq, source_index);
                match row.actions.iter_mut().find(|(a, _)| a == action) {
                    Some((_, seen)) => *seen = (*seen).min(at_key),
                    None => row.actions.push((*action, at_key)),
                }
            }
            match source.by {
                None => row.own = true,
                Some(by) => match row
                    .by
                    .iter_mut()
                    .find(|(_, b)| b.session_id == by.session_id)
                {
                    Some((seen, _)) => *seen = (*seen).min(first),
                    None => row.by.push((first, by)),
                },
            }
            row.count = row.count.saturating_add(path.count);
            if let Some(read) = path.read {
                row.read = row.read.max(Some(key(read, source_index)));
            }
            if let Some((seq, from)) = &path.from {
                let moved = key(*seq, source_index);
                if row.from.is_none_or(|(seen, _)| moved > seen) {
                    row.from = Some((moved, from));
                }
            }
            row.changes.extend(
                path.changes
                    .iter()
                    .map(|(seq, id)| (key(*seq, source_index), id.as_str())),
            );
        }
    }
    // Rows are made in the order first touched, as the hit by hit table
    // makes them.
    merged.sort_by_key(|(_, row)| row.first);
    let mut rows = Rows::new(root);
    for (path, mut row) in merged {
        let index = rows.row_at(path, row.entry_id, row.last.0);
        row.actions.sort_by_key(|(_, at)| *at);
        row.by.sort_by_key(|(at, _)| *at);
        row.changes.sort_by_key(|(at, _)| *at);
        let item = &mut rows.out[index];
        item.actions = row
            .actions
            .iter()
            .map(|(action, _)| action.as_str().to_string())
            .collect();
        item.by = row.by.into_iter().map(|(_, by)| by.clone()).collect();
        item.own = row.own;
        item.count = row.count;
        item.read_at_ms = row.read.map(|(at_ms, ..)| at_ms);
        item.from = row.from.map(|(_, from)| absolute(from, root));
        rows.changes[index] = row
            .changes
            .into_iter()
            .map(|(_, id)| id.to_string())
            .collect();
        rows.in_transcript[index] = true;
    }
    finish(rows, turn_files, stale)
}

/// The files of a `shell::turns::list` answer; a file a subagent changed
/// names it in `agent`.
pub fn turn_files(answer: &Value, session_id: &str) -> Vec<TurnFile> {
    let mut out = Vec::new();
    for turn in answer
        .get("turns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let turn_id = turn
            .get("turn_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let at_ms = turn
            .get("ended_at")
            .and_then(Value::as_i64)
            .or_else(|| turn.get("started_at").and_then(Value::as_i64))
            .unwrap_or(0);
        for file in turn
            .get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(path) = str_at(file, "path") else {
                continue;
            };
            let action = match file.get("kind").and_then(Value::as_str) {
                Some("created") => Action::Created,
                Some("modified") => Action::Edited,
                Some("deleted") => Action::Deleted,
                Some("moved") => Action::Moved,
                _ => continue,
            };
            let by = file
                .get("agent")
                .and_then(|agent| {
                    Some(FileBy {
                        session_id: str_at(agent, "session_id")?.to_string(),
                        name: str_at(agent, "name").map(str::to_string),
                    })
                })
                .filter(|by| by.session_id != session_id);
            out.push(TurnFile {
                path: path.to_string(),
                action,
                by,
                at_ms,
                entry_id: crate::ids::assistant_entry_id(turn_id, 0),
            });
        }
    }
    out
}

// ── reading the ide (best effort) ──

/// Change counts by change id, the [`CHANGE_CACHE`] most recently learnt. A
/// change the journal no longer has (the ide restarted, or its journal of
/// 128 changes moved on) is remembered as `None`; a failed read is tried
/// again later.
#[derive(Default)]
struct CountCache {
    counts: ChangeCounts,
    /// Ids in the order learnt, for the eviction.
    order: VecDeque<String>,
}

impl CountCache {
    /// Remember one change; past `max` changes the oldest learnt go.
    fn remember(&mut self, change_id: String, counts: Option<(u32, u32)>, max: usize) {
        if self.counts.insert(change_id.clone(), counts).is_none() {
            self.order.push_back(change_id);
        }
        while self.counts.len() > max {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.counts.remove(&oldest);
        }
    }
}

static CHANGE_COUNT_CACHE: LazyLock<Mutex<CountCache>> =
    LazyLock::new(|| Mutex::new(CountCache::default()));

/// What the cache knows of `ids` (only those it knows).
pub fn known_counts<'a>(ids: impl IntoIterator<Item = &'a String>) -> ChangeCounts {
    let cache = CHANGE_COUNT_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    ids.into_iter()
        .filter_map(|id| cache.counts.get(id).map(|counts| (id.clone(), *counts)))
        .collect()
}

pub(crate) fn remember_count(change_id: String, counts: Option<(u32, u32)>) {
    CHANGE_COUNT_CACHE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remember(change_id, counts, CHANGE_CACHE);
}

/// Changes the cache holds now.
pub fn counts_cached() -> usize {
    CHANGE_COUNT_CACHE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .counts
        .len()
}

#[cfg(test)]
pub(crate) fn clear_counts() {
    let mut cache = CHANGE_COUNT_CACHE.lock().unwrap_or_else(|p| p.into_inner());
    cache.counts.clear();
    cache.order.clear();
}

/// The counts of a `coder::change-diff` answer: `None` for a binary change.
pub fn diff_counts(answer: &Value) -> Option<(u32, u32)> {
    if answer.get("is_binary").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let old = answer.get("old_contents").and_then(Value::as_str)?;
    let new = answer.get("new_contents").and_then(Value::as_str)?;
    Some(line_counts(old, new))
}

async fn read_change(iii: Arc<iii_sdk::IIIClient>, change_id: String) {
    let request = iii_sdk::protocol::CallRequest {
        function_id: CHANGE_DIFF_ID.into(),
        payload: json!({ "change_id": change_id }),
        action: None,
        timeout_ms: Some(10_000),
    };
    match iii.call(request).await {
        Ok(out) => {
            let out = out.get("value").cloned().unwrap_or(out);
            remember_count(change_id, diff_counts(&out));
        }
        Err(error) => {
            let text = error.to_string();
            if text.contains("no longer available") {
                remember_count(change_id, None);
            } else {
                tracing::debug!(%change_id, error = %text, "could not read a change diff");
            }
        }
    }
}

/// The line counts of the rows sent: the changes they need and the cache
/// lacks ([`CHANGE_READS`] newest) are read within [`CHANGE_BUDGET`]; a
/// reading that lands later serves the next call.
pub async fn read_change_counts(deps: &Deps, table: &mut Table) {
    let mut known = known_counts(table.changes.iter().flatten());
    let missing = table.missing_changes(|id| known.get(id).copied());
    if !missing.is_empty() && !deps.function_known_absent(CHANGE_DIFF_ID).await {
        let tasks: Vec<_> = missing
            .into_iter()
            .take(CHANGE_READS)
            .map(|id| tokio::spawn(read_change(deps.iii.clone(), id)))
            .collect();
        let _ = tokio::time::timeout(CHANGE_BUDGET, futures_util::future::join_all(tasks)).await;
        known = known_counts(table.changes.iter().flatten());
    }
    table.fill_counts(|id| known.get(id).copied());
}

/// The shell's turn log for `session_id`; `None` without the shell worker or
/// when it does not answer in time.
pub async fn read_turn_files(deps: &Deps, session_id: &str) -> Option<Vec<TurnFile>> {
    if deps.function_known_absent(SHELL_TURNS_LIST_ID).await {
        return None;
    }
    let request = iii_sdk::protocol::CallRequest {
        function_id: SHELL_TURNS_LIST_ID.into(),
        payload: json!({ "session_id": session_id }),
        action: None,
        timeout_ms: Some(TURNS_BUDGET.as_millis() as u64),
    };
    match tokio::time::timeout(TURNS_BUDGET, deps.iii.call(request)).await {
        Ok(Ok(out)) => {
            let out = out.get("value").unwrap_or(&out);
            Some(turn_files(out, session_id))
        }
        Ok(Err(error)) => {
            tracing::debug!(session_id, %error, "could not read the shell's turn log");
            None
        }
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests;
