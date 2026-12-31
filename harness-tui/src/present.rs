//! How a function call reads in the transcript: a verb and a target
//! (`Read(src/app.rs)`), a one-line outcome under `⎿`, and a diff preview
//! for edits. Consecutive lookups fold into one "Explored" group.

use std::path::Path;

use serde_json::Value;

use crate::model::{CallStatus, CallView};
use crate::text::one_line;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Muted,
    Ok,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Add,
    Hunk,
    /// A range of lines an op replaced or removed, whose old text the
    /// arguments do not carry.
    Removed(u64),
    /// An operation shown as it was sent because its arguments do not say
    /// which lines change (a regex replace): never counted.
    Op,
}

fn str_at<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// A path relative to the working directory when it is inside it. The
/// prefix is compared by path components, so `/repo-old/x` is not inside
/// `/repo`.
pub fn short_path(path: &str, cwd: &str) -> String {
    if cwd.is_empty() {
        return path.to_string();
    }
    match Path::new(path).strip_prefix(cwd) {
        Ok(rest) if !rest.as_os_str().is_empty() => rest.to_string_lossy().into_owned(),
        _ => path.to_string(),
    }
}

fn paths(args: &Value, cwd: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(path) = args.get("path").and_then(Value::as_str) {
        out.push(short_path(path, cwd));
    }
    for key in ["paths", "files"] {
        for item in args
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let path = item
                .as_str()
                .or_else(|| item.get("path").and_then(Value::as_str));
            if let Some(path) = path {
                out.push(short_path(path, cwd));
            }
        }
    }
    out
}

fn joined(items: &[String]) -> String {
    match items.len() {
        0 => String::new(),
        1 | 2 => items.join(", "),
        n => format!("{}, {} +{}", items[0], items[1], n - 2),
    }
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn command_line(args: &Value) -> String {
    let command = str_at(args, "command");
    let rest = strings(args, "args");
    if matches!(command, "bash" | "sh" | "zsh") && rest.first().is_some_and(|a| a == "-c") {
        return rest.get(1).cloned().unwrap_or_default();
    }
    let mut line = command.to_string();
    for arg in rest {
        line.push(' ');
        if arg.contains(char::is_whitespace) {
            line.push_str(&format!("\"{arg}\""));
        } else {
            line.push_str(&arg);
        }
    }
    line
}

/// `Verb` and `target` for the call's headline. The target is empty when
/// the arguments are unknown (an elided entry); the call's description,
/// when it has one, stands in for it.
pub fn title(call: &CallView, cwd: &str) -> (String, String) {
    let args = &call.arguments;
    let function = call.function_id.as_str();
    let (verb, target): (&str, String) = match function {
        "coder::read-file" | "shell::fs::read" => ("Read", joined(&paths(args, cwd))),
        "coder::update-file" | "shell::fs::sed" => ("Update", joined(&paths(args, cwd))),
        "coder::create-file" | "shell::fs::write" => ("Write", joined(&paths(args, cwd))),
        "coder::delete-file" | "shell::fs::rm" => ("Delete", joined(&paths(args, cwd))),
        "coder::move" | "shell::fs::mv" => {
            let from = ["from", "src"]
                .iter()
                .map(|k| str_at(args, k))
                .find(|s| !s.is_empty())
                .unwrap_or("");
            let to = ["to", "dst"]
                .iter()
                .map(|k| str_at(args, k))
                .find(|s| !s.is_empty())
                .unwrap_or("");
            (
                "Move",
                format!("{} → {}", short_path(from, cwd), short_path(to, cwd)),
            )
        }
        "coder::search" | "shell::fs::grep" => {
            let query = ["query", "pattern"]
                .iter()
                .map(|k| str_at(args, k))
                .find(|s| !s.is_empty())
                .unwrap_or("");
            let path = short_path(str_at(args, "path"), cwd);
            let target = if query.is_empty() {
                String::new()
            } else if path.is_empty() || path == "." || path == cwd {
                format!("\"{query}\"")
            } else {
                format!("\"{query}\" in {path}")
            };
            ("Search", target)
        }
        "coder::list-folder" | "coder::tree" | "shell::fs::ls" => {
            ("List", joined(&paths(args, cwd)))
        }
        "shell::exec" | "shell::exec_bg" => ("Run", command_line(args)),
        "shell::status" | "shell::kill" => ("Job", str_at(args, "job_id").to_string()),
        "harness::spawn" => {
            let name = args
                .pointer("/display/name")
                .and_then(Value::as_str)
                .map_or_else(|| one_line(str_at(args, "task")), str::to_string);
            ("Spawn", name)
        }
        "harness::send" => ("Send", one_line(str_at(args, "message"))),
        "harness::ask" => {
            let headers: Vec<String> = args
                .get("questions")
                .and_then(Value::as_array)
                .map(|qs| qs.iter().map(|q| str_at(q, "header").to_string()).collect())
                .unwrap_or_default();
            ("Ask", headers.join(" · "))
        }
        "harness::ask::secret" => ("Ask for a secret", str_at(args, "label").to_string()),
        "harness::observe" => ("Observe", str_at(args, "function_id").to_string()),
        "harness::unobserve" | "harness::observers::dispose" => {
            ("Unobserve", str_at(args, "id").to_string())
        }
        "engine::functions::info" => {
            let mut ids = strings(args, "function_ids");
            if ids.is_empty() && !str_at(args, "function_id").is_empty() {
                ids.push(str_at(args, "function_id").to_string());
            }
            ("Contract", joined(&ids))
        }
        "engine::functions::list" => {
            let filter = ["prefix", "search", "worker"]
                .iter()
                .map(|k| str_at(args, k))
                .find(|s| !s.is_empty())
                .unwrap_or("");
            ("Functions", filter.to_string())
        }
        "directory::search_functions" => ("Discover", strings(args, "capabilities").join(" · ")),
        "directory::skills::get" => ("Skill", str_at(args, "id").to_string()),
        "fp::batch" => {
            let count = args
                .get("calls")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            ("Batch", format!("{count} calls"))
        }
        "fp::pipe" => {
            let steps: Vec<String> = args
                .get("through")
                .and_then(Value::as_array)
                .map(|s| {
                    s.iter()
                        .map(|step| str_at(step, "function").to_string())
                        .collect()
                })
                .unwrap_or_default();
            ("Pipe", steps.join(" → "))
        }
        f if f.starts_with("browser::") => {
            let target = ["url", "session_id"]
                .iter()
                .map(|k| str_at(args, k))
                .find(|s| !s.is_empty())
                .unwrap_or("");
            ("Browse", target.to_string())
        }
        f if f.starts_with("github::") => {
            let what = f.trim_start_matches("github::").replace("::", " ");
            let number = args
                .get("number")
                .and_then(Value::as_u64)
                .map(|n| format!("#{n}"))
                .unwrap_or_default();
            (
                "GitHub",
                format!("{what} {}{number}", str_at(args, "repo"))
                    .trim()
                    .to_string(),
            )
        }
        f if f.starts_with("state::") => {
            let key = [str_at(args, "scope"), str_at(args, "key")]
                .iter()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("/");
            ("State", key)
        }
        f => (f, String::new()),
    };
    let verb = if verb.is_empty() { "Call" } else { verb };
    (verb.to_string(), one_line(&target))
}

/// Lookups that fold into one "Explored" group when they run back to back.
pub fn is_exploration(function_id: &str) -> bool {
    matches!(
        function_id,
        "coder::read-file"
            | "coder::search"
            | "coder::list-folder"
            | "coder::tree"
            | "coder::info"
            | "shell::fs::read"
            | "shell::fs::ls"
            | "shell::fs::stat"
            | "shell::fs::grep"
            | "shell::status"
            | "shell::list"
            | "engine::functions::info"
            | "engine::functions::list"
            | "engine::workers::list"
            | "engine::workers::info"
            | "directory::search_functions"
            | "directory::skills::get"
            | "directory::skills::list"
            | "directory::agents::list"
            | "harness::status"
            | "harness::session-tree"
            | "harness::observers::list"
            | "state::get"
            | "state::list"
            | "session::get"
            | "session::list"
            | "session::messages"
            | "session::messages-tail"
            | "session::messages-range"
            | "session::get-message"
            | "session::list-attachments"
            | "session::get-attachment"
            | "session::read-attachment"
    )
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "4 files, 2 searches, 1 lookup" for a group of lookups.
pub fn group_summary<'a>(calls: impl IntoIterator<Item = &'a CallView>) -> String {
    let (mut files, mut searches, mut lookups) = (0, 0, 0);
    for call in calls {
        match call.function_id.as_str() {
            "coder::read-file" | "shell::fs::read" => {
                files += paths(&call.arguments, "").len().max(1)
            }
            "coder::search" | "shell::fs::grep" => searches += 1,
            _ => lookups += 1,
        }
    }
    let mut parts = Vec::new();
    if files > 0 {
        parts.push(plural(files, "file", "files"));
    }
    if searches > 0 {
        parts.push(plural(searches, "search", "searches"));
    }
    if lookups > 0 {
        parts.push(plural(lookups, "lookup", "lookups"));
    }
    parts.join(", ")
}

fn first_line(text: &str) -> String {
    one_line(text.lines().find(|l| !l.trim().is_empty()).unwrap_or(""))
}

fn count_array(value: &Value, key: &str) -> usize {
    value.get(key).and_then(Value::as_array).map_or(0, Vec::len)
}

/// Whether a `shell::exec` result ran to a zero exit. A run that timed out
/// or reports no exit code did not succeed, whatever it printed: a missing
/// code is never read as 0.
pub fn exec_succeeded(v: &Value) -> bool {
    v.get("timed_out").and_then(Value::as_bool) != Some(true)
        && v.get("exit_code").and_then(Value::as_i64) == Some(0)
}

/// The outcome of a `shell::exec` result: passing tests are counted only
/// for a run that succeeded.
fn exec_outcome(v: &Value) -> (String, Kind) {
    if v.get("timed_out").and_then(Value::as_bool) == Some(true) {
        return ("timed out".to_string(), Kind::Error);
    }
    let Some(code) = v.get("exit_code").and_then(Value::as_i64) else {
        return ("no exit code".to_string(), Kind::Error);
    };
    let stdout = str_at(v, "stdout");
    if code == 0 {
        let mut suites = stdout
            .lines()
            .filter_map(|line| {
                let (count, rest) = line
                    .trim()
                    .strip_prefix("test result: ok. ")?
                    .split_once(" passed; ")?;
                rest.starts_with("0 failed;")
                    .then(|| count.parse::<usize>().ok())
                    .flatten()
            })
            .peekable();
        if suites.peek().is_some() {
            let passed = suites.fold(0usize, usize::saturating_add);
            return (
                format!("{} passed", plural(passed, "test", "tests")),
                Kind::Ok,
            );
        }
    }
    let kind = if code == 0 { Kind::Muted } else { Kind::Error };
    let lines = stdout.lines().count();
    (
        format!("exit {code} · {}", plural(lines, "line", "lines")),
        kind,
    )
}

/// The line under `⎿`: what the call did, or why it failed.
pub fn outcome(call: &CallView) -> (String, Kind) {
    let result = match (call.status(), &call.result) {
        (CallStatus::Running, _) | (_, None) => return ("running…".to_string(), Kind::Warn),
        (_, Some(result)) => result,
    };
    if result.elided {
        return ("done".to_string(), Kind::Muted);
    }
    if result.is_error {
        let line = first_line(&result.text);
        return (
            if line.is_empty() {
                "failed".to_string()
            } else {
                format!("Error: {line}")
            },
            Kind::Error,
        );
    }
    if call.function_id == "harness::ask" {
        let n = count_array(&call.arguments, "questions").max(1);
        return (
            format!("{} for you", plural(n, "question", "questions")),
            Kind::Muted,
        );
    }
    if call.function_id == "harness::ask::secret" {
        // Entered on its card only: a terminal shows what is typed.
        let open = "open this chat in the console to enter it";
        return (open.to_string(), Kind::Muted);
    }
    let value: Option<Value> = serde_json::from_str(&result.text).ok();
    let function = call.function_id.as_str();
    if let Some(v) = &value {
        match function {
            "shell::exec" if v.is_object() => return exec_outcome(v),
            "shell::exec_bg" => return (format!("job {}", str_at(v, "job_id")), Kind::Muted),
            "coder::read-file" => {
                if let Some(n) = v.get("lines_returned").and_then(Value::as_u64) {
                    return (plural(n as usize, "line", "lines"), Kind::Muted);
                }
                let files = count_array(v, "results");
                if files > 0 {
                    return (plural(files, "file", "files"), Kind::Muted);
                }
            }
            "coder::search" => {
                let n = count_array(v, "content_matches") + count_array(v, "path_matches");
                let truncated = v.get("truncated").and_then(Value::as_bool).unwrap_or(false);
                let text = plural(n, "match", "matches");
                return (
                    if truncated {
                        format!("{text}, truncated")
                    } else {
                        text
                    },
                    Kind::Muted,
                );
            }
            "coder::update-file" | "coder::create-file" => {
                let (adds, dels) = diff_counts(&diff(call));
                return (format!("+{adds} −{dels}"), Kind::Ok);
            }
            "harness::observe" => {
                return (
                    format!("observer {}", str_at(v, "observer_id")),
                    Kind::Muted,
                );
            }
            _ => {}
        }
    }
    if let Some(child) = call.child_session() {
        return (format!("sub-agent {child}"), Kind::Muted);
    }
    let line = first_line(&result.text);
    (
        if line.is_empty() {
            "done".to_string()
        } else {
            line
        },
        Kind::Muted,
    )
}

/// What an edit changes, from its arguments: added text and the line
/// ranges an op touches. A regex replace shows as an operation row
/// instead: its arguments do not establish changed lines.
pub fn diff(call: &CallView) -> Vec<(DiffKind, String)> {
    let mut out = Vec::new();
    if call.elided {
        return out;
    }
    let files = edit_files(&call.arguments);
    let many = files.len() > 1;
    for file in files {
        if many {
            out.push((DiffKind::Hunk, str_at(file, "path").to_string()));
        }
        out.extend(file_diff(&call.function_id, file));
    }
    out
}

pub fn edit_files(args: &Value) -> &[Value] {
    args["files"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(args))
}

pub fn file_diff(function: &str, file: &Value) -> Vec<(DiffKind, String)> {
    let mut out = Vec::new();
    match function {
        "coder::create-file" => {
            out.extend(
                str_at(file, "content")
                    .lines()
                    .map(|l| (DiffKind::Add, l.to_string())),
            );
        }
        "coder::update-file" => {
            let mut unshown = false;
            for op in update_ops(file) {
                unshown |= !op_diff(&op, &mut out);
            }
            // Part of the spec has no diff form: the spec itself shows it,
            // or that part would vanish behind the lines that do.
            if unshown && !out.is_empty() {
                out.push((
                    DiffKind::Hunk,
                    serde_json::to_string_pretty(file).unwrap_or_default(),
                ));
            }
        }
        _ => {}
    }
    out
}

/// The op names `coder::update-file` also reads as keys of a file spec, each
/// holding one op body or an array of them, in the order it reads them.
const GROUPED_OPS: [&str; 4] = ["insert", "remove", "update_lines", "replace"];

/// Every op of a `coder::update-file` file spec, as the worker reads them:
/// those in `ops`, then those grouped under their op name
/// (`"replace": [...]`), tagged with it. One spec may carry both.
pub fn update_ops(file: &Value) -> Vec<Value> {
    let mut ops = file
        .get("ops")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for tag in GROUPED_OPS {
        let bodies = match file.get(tag) {
            None => continue,
            Some(Value::Array(bodies)) => bodies.clone(),
            Some(body) => vec![body.clone()],
        };
        for mut body in bodies {
            if let Some(keys) = body.as_object_mut() {
                keys.entry("op").or_insert_with(|| tag.into());
            }
            ops.push(body);
        }
    }
    ops
}

/// A regex replace as an operation row: its pattern, its replacement
/// template and the options it was sent with. The arguments do not say how
/// many lines it changes, if any (`expect_matches: 0` changes none).
fn replace_row(op: &Value) -> String {
    let row = format!(
        "replace `{}` → `{}`",
        one_line(str_at(op, "pattern")),
        one_line(str_at(op, "replacement"))
    );
    let options = ["expect_matches", "ignore_case", "dot_matches_newline"]
        .into_iter()
        .filter_map(|name| match op.get(name)? {
            Value::Bool(true) => Some(name.to_string()),
            Value::Number(n) => Some(format!("{name} {n}")),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(", ");
    if options.is_empty() {
        row
    } else {
        format!("{row} ({options})")
    }
}

/// Append what `op` changes to `out`; false when it has no diff form.
fn op_diff(op: &Value, out: &mut Vec<(DiffKind, String)>) -> bool {
    let number = |key: &str| op.get(key).and_then(Value::as_u64).unwrap_or(0);
    let added = |key: &str| {
        str_at(op, key)
            .lines()
            .map(|l| (DiffKind::Add, l.to_string()))
            .collect::<Vec<_>>()
    };
    match op_kind(op).unwrap_or_default() {
        "replace" => out.push((DiffKind::Op, replace_row(op))),
        "update_lines" => {
            out.push(removed_range(number("from_line"), number("to_line")));
            out.extend(added("content"));
        }
        "insert" => {
            out.push((DiffKind::Hunk, format!("before line {}", number("at_line"))));
            out.extend(added("content"));
        }
        "remove" => out.push(removed_range(number("from_line"), number("to_line"))),
        _ => return false,
    }
    true
}

/// The op a `coder::update-file` entry names. Without its `op` tag the
/// worker infers the one op whose required keys it has and whose keys it
/// all allows; so does this, so the edit it applied is the one shown.
fn op_kind(op: &Value) -> Option<&str> {
    let keys = op.as_object()?;
    if let Some(tag) = keys.get("op") {
        return tag.as_str();
    }
    // (op, required keys, optional keys), as the worker declares them.
    const SHAPES: [(&str, &[&str], &[&str]); 4] = [
        ("insert", &["at_line", "content"], &[]),
        ("remove", &["from_line", "to_line"], &[]),
        ("update_lines", &["from_line", "to_line", "content"], &[]),
        (
            "replace",
            &["pattern", "replacement"],
            &["ignore_case", "dot_matches_newline", "expect_matches"],
        ),
    ];
    let mut fitting = SHAPES.iter().filter(|(_, required, optional)| {
        required.iter().all(|k| keys.contains_key(*k))
            && keys
                .keys()
                .all(|k| required.contains(&k.as_str()) || optional.contains(&k.as_str()))
    });
    match (fitting.next(), fitting.next()) {
        (Some((tag, ..)), None) => Some(tag),
        _ => None,
    }
}

fn removed_range(from: u64, to: u64) -> (DiffKind, String) {
    let n = to.saturating_sub(from).saturating_add(1);
    let label = format!("{n} line{} at {from}-{to}", if n == 1 { "" } else { "s" });
    (DiffKind::Removed(n), label)
}

pub fn diff_counts(lines: &[(DiffKind, String)]) -> (usize, usize) {
    lines
        .iter()
        .fold((0, 0), |(adds, dels), (kind, _)| match kind {
            DiffKind::Add => (adds.saturating_add(1), dels),
            DiffKind::Removed(n) => (
                adds,
                dels.saturating_add(usize::try_from(*n).unwrap_or(usize::MAX)),
            ),
            DiffKind::Hunk | DiffKind::Op => (adds, dels),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(function_id: &str, arguments: Value) -> CallView {
        CallView {
            key: "c".to_string(),
            entry_id: "e".to_string(),
            function_id: function_id.to_string(),
            description: Some("Ler o arquivo".to_string()),
            arguments,
            elided: false,
            result: None,
        }
    }

    #[test]
    fn read_file_shows_paths_relative_to_the_working_directory() {
        let c = call("coder::read-file", json!({ "path": "/repo/src/app.rs" }));
        assert_eq!(
            title(&c, "/repo"),
            ("Read".to_string(), "src/app.rs".to_string())
        );
    }

    /// A secret is entered in the console: here the row says so, whatever the
    /// model was told, and no question waits for an answer.
    #[test]
    fn a_request_for_a_secret_points_to_the_console() {
        let mut c = call(
            "harness::ask::secret",
            json!({ "label": "npm token", "reason": "To publish.",
                "command": { "command": "npm", "args": ["publish"], "cwd": "/w" },
                "fields": [{ "name": "NPM_TOKEN", "label": "Token" }] }),
        );
        assert_eq!(
            title(&c, "/repo"),
            ("Ask for a secret".to_string(), "npm token".to_string())
        );
        c.result = Some(crate::model::CallResult {
            entry_id: "r".to_string(),
            is_error: false,
            text: "The card is now shown to the user.".to_string(),
            details: Value::Null,
            elided: false,
        });
        assert_eq!(
            outcome(&c).0,
            "open this chat in the console to enter it".to_string()
        );
        let items = [crate::model::Item::Call(Box::new(c))];
        assert_eq!(crate::model::pending_ask(&items), None);
    }

    #[test]
    fn a_sibling_directory_with_the_same_prefix_stays_absolute() {
        assert_eq!(
            (
                short_path("/repo-old/x", "/repo"),
                short_path("/repo/x", "/repo")
            ),
            ("/repo-old/x".to_string(), "x".to_string())
        );
    }

    #[test]
    fn session_writes_are_not_lookups() {
        assert_eq!(
            (
                is_exploration("session::messages-tail"),
                is_exploration("session::delete")
            ),
            (true, false)
        );
    }

    #[test]
    fn shell_scripts_show_the_script() {
        let c = call(
            "shell::exec",
            json!({ "command": "bash", "args": ["-c", "cargo test --locked"] }),
        );
        assert_eq!(title(&c, "/repo").1, "cargo test --locked");
    }

    #[test]
    fn a_call_without_arguments_has_no_target() {
        let c = call("coder::read-file", Value::Null);
        assert_eq!(title(&c, "/repo").1, "");
    }

    #[test]
    fn update_file_diff_counts_the_lines_its_arguments_establish() {
        let c = call(
            "coder::update-file",
            json!({ "files": [{ "path": "a.rs", "ops": [
                { "op": "insert", "at_line": 1, "content": "new\nmore" },
                { "op": "remove", "from_line": 4, "to_line": 4 }
            ]}]}),
        );
        assert_eq!(diff_counts(&diff(&c)), (2, 1));
    }

    #[test]
    fn replaced_line_ranges_count_as_removed_lines() {
        let c = call(
            "coder::update-file",
            json!({ "files": [{ "path": "a.rs", "ops": [
                { "op": "update_lines", "from_line": 3, "to_line": 16, "content": "a\nb" }
            ]}]}),
        );
        assert_eq!(diff_counts(&diff(&c)), (2, 14));
    }

    #[test]
    fn an_untagged_op_is_read_as_the_worker_infers_it() {
        let ops = [
            json!({ "at_line": 3, "content": "a" }),
            json!({ "from_line": 2, "to_line": 4 }),
            json!({ "from_line": 2, "to_line": 4, "content": "a" }),
            json!({ "pattern": "x", "replacement": "y", "ignore_case": true }),
            // An unknown key, or keys of two ops, infer nothing.
            json!({ "at_line": 3, "content": "a", "lines": 1 }),
            json!({ "pattern": "x", "content": "a" }),
        ];
        let kinds: Vec<_> = ops.iter().map(op_kind).collect();
        assert_eq!(
            kinds,
            [
                Some("insert"),
                Some("remove"),
                Some("update_lines"),
                Some("replace"),
                None,
                None
            ]
        );
    }

    #[test]
    fn untagged_ops_count_in_the_diff() {
        let c = call(
            "coder::update-file",
            json!({ "files": [{ "path": "a.rs", "ops": [
                { "at_line": 3, "content": "a\nb" },
                { "from_line": 2, "to_line": 4 },
                { "from_line": 2, "to_line": 4, "content": "a" },
                { "pattern": "x", "replacement": "y" }
            ]}]}),
        );
        assert_eq!(diff_counts(&diff(&c)), (3, 6));
    }

    #[test]
    fn a_regex_replace_is_an_operation_row_that_changes_no_counted_line() {
        // Tagged, untagged and grouped: the same operation, never a diff.
        let body = json!({ "pattern": "a(b)", "replacement": "z\nx", "expect_matches": 0, "ignore_case": true });
        let mut tagged = body.clone();
        tagged["op"] = json!("replace");
        let specs = [
            json!({ "path": "a.rs", "ops": [tagged] }),
            json!({ "path": "a.rs", "ops": [body.clone()] }),
            json!({ "path": "a.rs", "replace": [body] }),
        ];
        let row = (
            DiffKind::Op,
            "replace `a(b)` → `z x` (expect_matches 0, ignore_case)".to_string(),
        );
        let shown: Vec<_> = specs
            .iter()
            .map(|spec| file_diff("coder::update-file", spec))
            .map(|lines| (diff_counts(&lines), lines))
            .collect();
        assert_eq!(shown, vec![((0, 0), vec![row]); 3]);
    }

    #[test]
    fn a_replace_beside_a_literal_insert_leaves_only_the_insert_counted() {
        let c = call(
            "coder::update-file",
            json!({ "path": "a.rs", "ops": [
                { "op": "insert", "at_line": 2, "content": "a\nb" },
                { "op": "replace", "pattern": "x", "replacement": "y" }
            ]}),
        );
        assert_eq!(diff_counts(&diff(&c)), (2, 0));
    }

    #[test]
    fn grouped_ops_show_beside_the_ops_list() {
        let c = call(
            "coder::update-file",
            json!({ "path": "a.rs",
                "ops": [{ "at_line": 3, "content": "a" }],
                "replace": [{ "pattern": "x", "replacement": "y" }],
                "remove": { "from_line": 8, "to_line": 9 }
            }),
        );
        assert_eq!(diff_counts(&diff(&c)), (1, 2));
    }

    #[test]
    fn an_op_without_a_diff_keeps_the_raw_spec_in_view() {
        let file = json!({ "path": "a.rs", "ops": [
            { "at_line": 3, "content": "a" },
            { "op": "rename", "to": "b.rs" }
        ]});
        let lines = file_diff("coder::update-file", &file);
        assert!(
            lines
                .iter()
                .any(|(kind, text)| *kind == DiffKind::Hunk && text.contains("rename"))
        );
    }

    #[test]
    fn lookups_are_summarised_by_kind() {
        let calls = vec![
            call("coder::read-file", json!({ "paths": ["a", "b"] })),
            call("coder::search", json!({ "query": "x" })),
            call("engine::functions::info", json!({})),
        ];
        assert_eq!(group_summary(&calls), "2 files, 1 search, 1 lookup");
    }

    #[test]
    fn a_run_that_timed_out_or_has_no_exit_code_is_not_a_success() {
        let passing = "test result: ok. 12 passed; 0 failed; 0 ignored";
        let outcomes = [
            json!({"exit_code":0,"timed_out":true,"stdout":passing}),
            json!({"exit_code":null,"timed_out":false,"stdout":passing}),
            json!({"stdout":passing}),
        ]
        .map(|body| {
            let mut run = call("shell::exec", json!({ "command": "cargo test" }));
            run.result = Some(crate::model::CallResult {
                entry_id: "r".to_string(),
                is_error: false,
                text: body.to_string(),
                details: Value::Null,
                elided: false,
            });
            outcome(&run)
        });
        let failed = |text: &str| (text.to_string(), Kind::Error);
        assert_eq!(
            outcomes,
            [
                failed("timed out"),
                failed("no exit code"),
                failed("no exit code")
            ]
        );
    }
}
