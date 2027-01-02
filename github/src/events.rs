//! `github::on-called`, the private function this worker calls after every
//! `github::*` function runs, and the summarizers that turn a call's argv +
//! result into the short human strings the console activity feed renders.
//!
//! After every `github::*` function runs, [`run_and_emit`] calls
//! `github::on-called` fire-and-forget (`CallAction::Void`) with the call and
//! a bounded result summary, when anything observes it. Its handler returns
//! the event, and iii delivers each call to every observer (the console page
//! observes it with `capture: ['output']`). Emission is best-effort: a slow or
//! absent observer never blocks or fails the real call.

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::argv::{Part, Takes, parts};

/// The function the console observes for the activity feed.
pub const ON_CALLED_FN: &str = "github::on-called";

/// Result/args summaries are bounded so a huge diff or body can never bloat the
/// event past what the feed row needs.
const MAX_SUMMARY: usize = 512;
pub(crate) const MAX_ARGS: usize = 256;

/// The result PREVIEW carried alongside the one-line summary is budgeted so the
/// event stays small no matter how big the underlying gh output was.
/// List previews keep at most this many items (with the true total recorded);
/// object/text/diff/outcome previews are byte-capped.
const PREVIEW_MAX_ITEMS: usize = 12;
const PREVIEW_MAX_BYTES: usize = 6144;
/// Per-item value cap for a projected list entry (an `author`/`repository`
/// object stays whole; a rogue long field is trimmed).
const PREVIEW_ITEM_VALUE_BYTES: usize = 512;
/// Long top-level strings on a projected object (a PR body, release notes) are
/// trimmed to this before the object is re-measured against the byte budget.
const PREVIEW_STRING_BYTES: usize = 1024;
/// Each stream of an outcome preview is capped independently so a chatty
/// stdout AND stderr together still fit the budget.
const PREVIEW_STREAM_BYTES: usize = PREVIEW_MAX_BYTES / 2;

/// One `github::on-called` event: the call that ran plus a short, human result
/// summary. The function's handler returns it, so observers that deliver
/// `output` receive it as is; the console renders it directly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CalledEvent {
    /// The `github::*` function id that ran.
    pub function_id: String,
    /// One-line echo of the salient input (repo, number, query), bodies and the
    /// `--json` field list stripped.
    pub args_summary: String,
    /// `owner/name` when the call named one, else null.
    pub repo: Option<String>,
    /// True when the function returned Ok.
    pub ok: bool,
    /// True when it can have changed something on GitHub: what a list shows may
    /// be old now. False for a function, or a gh command, that only reads.
    #[serde(default)]
    pub wrote: bool,
    /// Wall-clock duration of the wrapped handler, in ms.
    pub duration_ms: u64,
    /// Short human string derived from the result (e.g. "3 pull requests") —
    /// the collapsed row header.
    pub result_summary: String,
    /// Which renderer the UI should use for [`Self::result_preview`], derived
    /// from the response envelope + function id:
    /// `"list" | "object" | "text" | "diff" | "outcome"`.
    pub kind: String,
    /// The ACTUAL result, budgeted small (see the `PREVIEW_*` caps): a
    /// projected + truncated slice of what the call returned so the feed shows
    /// the substance, not just a count. `null` when there is nothing useful.
    pub result_preview: Value,
    /// RFC 3339 UTC timestamp of completion.
    pub timestamp: String,
}

/// Calls `github::on-called` with each event. Holds the client; cheap to
/// clone into each function handler.
#[derive(Clone)]
pub struct CalledEmitter {
    iii: Arc<IIIClient>,
}

impl CalledEmitter {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self { iii }
    }

    /// Whether `github::on-called` has an active observer: one atomic load.
    pub fn is_observed(&self) -> bool {
        self.iii.is_observed(ON_CALLED_FN)
    }

    /// Call `github::on-called` with `event`, fire-and-forget. Failures are
    /// logged and swallowed — the real call already returned.
    pub async fn emit(&self, event: CalledEvent) {
        let payload = match serde_json::to_value(&event) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(error = %e, "github::on-called payload failed to serialize");
                return;
            }
        };
        let request = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(ON_CALLED_FN, payload)
        };
        if let Err(e) = self.iii.call(request).await {
            tracing::warn!(error = %e, "github::on-called call failed");
        }
    }
}

/// Register `github::on-called` (private: only this worker calls it; any
/// worker may observe it) and return the emitter that calls it. Call before
/// registering the functions so the emitter is ready to thread through them.
pub fn register_on_called(iii: &Arc<IIIClient>) -> CalledEmitter {
    let mut metadata = crate::titles::metadata(ON_CALLED_FN);
    // Most reads are reported here too: a live binding that answers each event
    // with a read of this worker has to leave them out.
    metadata["query_filters"] = json!({ "input.wrote": { "$eq": true } });
    iii.register_function(
        ON_CALLED_FN,
        RegisterFunction::new(|event: CalledEvent| Ok::<_, Error>(event))
            .description(
                "Called after each github function runs; returns the event: the call (function_id, \
                 args_summary, repo, ok, duration_ms) and a short result summary and budgeted preview. \
                 Takes no args; observe it with filters on input.function_id or input.repo. Only the \
                 github worker calls it.",
            )
            .metadata(metadata)
            .private(),
    );
    CalledEmitter::new(iii.clone())
}

/// Run `fut` (the real handler), measure it, then call `github::on-called`
/// with the event. The wrapped handler's result is returned unchanged; the
/// emit never affects it (fire-and-forget, log-and-ignore on failure).
pub async fn run_and_emit<Resp, Fut>(
    emitter: &CalledEmitter,
    function_id: &'static str,
    args_summary: String,
    repo: Option<String>,
    wrote: bool,
    fut: Fut,
) -> Result<Resp, Error>
where
    Resp: Serialize,
    Fut: Future<Output = Result<Resp, Error>>,
{
    let started = std::time::Instant::now();
    let result = fut.await;
    let duration_ms = started.elapsed().as_millis() as u64;
    if !emitter.is_observed() {
        return result;
    }
    let (ok, result_summary, kind, result_preview) = match &result {
        Ok(resp) => {
            let value = serde_json::to_value(resp).unwrap_or(Value::Null);
            let (kind, preview) = preview(function_id, &value);
            (true, summarize(function_id, &value), kind, preview)
        }
        Err(e) => {
            // gh's words can hold a gist's id, link or contents.
            let msg = if is_gist(function_id) {
                GIST_FAILED.to_string()
            } else {
                e.to_string()
            };
            let (text, truncated) = truncate_bytes(&msg, PREVIEW_MAX_BYTES);
            (
                false,
                truncate(&msg, MAX_SUMMARY),
                "text".to_string(),
                json!({ "text": text, "truncated": truncated }),
            )
        }
    };
    let event = CalledEvent {
        function_id: function_id.to_string(),
        args_summary,
        repo,
        ok,
        wrote,
        duration_ms,
        result_summary,
        kind,
        result_preview,
        timestamp: now_rfc3339(),
    };
    // Detach the call so it can never delay the real call's return — the
    // event + emitter are owned by the spawned task.
    let emitter = emitter.clone();
    tokio::spawn(async move { emitter.emit(event).await });
    result
}

/// A SHORT human summary of a function's serialized result. Dispatches on the
/// response envelope (`{ value }` / `{ output }` / `{ diff }` / a `GhOutcome`)
/// and falls back to a bounded first-line/bytes description.
pub fn summarize(function_id: &str, result: &Value) -> String {
    let raw = match result {
        Value::Object(m) if m.contains_key("output") => {
            let said = |key| m.get(key).and_then(Value::as_str).unwrap_or("");
            let line = first_line(match said("output") {
                "" => said("note"),
                out => out,
            });
            if line.is_empty() {
                "ok".to_string()
            } else {
                line
            }
        }
        Value::Object(m) if m.contains_key("diff") => {
            let diff = m.get("diff").and_then(Value::as_str).unwrap_or("");
            let truncated = m.get("truncated").and_then(Value::as_bool).unwrap_or(false);
            let mut s = format!("{} diff", human_bytes(diff.len()));
            if truncated {
                s.push_str(", truncated");
            }
            s
        }
        Value::Object(m) if m.contains_key("value") => {
            summarize_value(function_id, m.get("value").unwrap_or(&Value::Null))
        }
        Value::Object(m) if m.contains_key("exit_code") || m.contains_key("stdout") => {
            summarize_outcome(m)
        }
        _ => first_line(&result.to_string()),
    };
    truncate(&raw, MAX_SUMMARY)
}

/// The `kind` discriminator + the budgeted `result_preview` for an event.
/// Dispatches on the SAME response envelope as [`summarize`] so the UI can pick
/// a renderer without re-parsing:
///
/// - `{ output }`  → `"text"`,   `{ text, truncated }` (byte-capped)
/// - `{ diff }`    → `"diff"`,   `{ diff, truncated }` (first ~6 KB kept)
/// - `{ value: [] }`→ `"list"`,  `{ items: [projected…], total }` (first N kept)
/// - `{ value: {} }`→ `"object"`, the object whole (under budget) or top-level
///   keys projected
/// - `{ exit_code|stdout }` → `"outcome"`, `{ exit_code, stdout, stderr, … }`
/// - anything else → `"object"`, the value projected to fit the byte budget
///
/// A `github::gist::*` result first loses what [`strip_gist`] takes out.
pub fn preview(function_id: &str, result: &Value) -> (String, Value) {
    if is_gist(function_id) {
        let mut result = result.clone();
        match result.get_mut("value") {
            Some(Value::Array(gists)) => gists.iter_mut().for_each(strip_gist),
            Some(gist) => strip_gist(gist),
            None => {}
        }
        return preview_envelope(function_id, &result);
    }
    preview_envelope(function_id, result)
}

/// What the event of a failed gist call says.
const GIST_FAILED: &str = "failed; only the caller gets the error";

fn is_gist(function_id: &str) -> bool {
    function_id.starts_with("github::gist::")
}

/// Take out of a gist what an observer must not get: its files' contents and,
/// unless it is known to be public, its id and links. A secret gist opens
/// without a login for whoever has either. Revisions and comments, which have
/// no `html_url`, stay as they are.
fn strip_gist(gist: &mut Value) {
    let Some(gist) = gist.as_object_mut() else {
        return;
    };
    if !gist.contains_key("html_url") {
        return;
    }
    let public = gist.get("public") == Some(&Value::Bool(true));
    if !public {
        for key in ["id", "html_url", "git_pull_url"] {
            gist.remove(key);
        }
    }
    let files = gist.get_mut("files").and_then(Value::as_array_mut);
    for file in files.into_iter().flatten().filter_map(Value::as_object_mut) {
        file.remove("content");
        if !public {
            file.remove("raw_url");
        }
    }
}

/// [`preview`] by response envelope.
fn preview_envelope(function_id: &str, result: &Value) -> (String, Value) {
    match result {
        Value::Object(m) if m.contains_key("output") => {
            let out = m.get("output").and_then(Value::as_str).unwrap_or("");
            let (text, truncated) = truncate_bytes(out, PREVIEW_MAX_BYTES);
            (
                "text".to_string(),
                json!({ "text": text, "truncated": truncated }),
            )
        }
        Value::Object(m) if m.contains_key("diff") => {
            let diff = m.get("diff").and_then(Value::as_str).unwrap_or("");
            let already = m.get("truncated").and_then(Value::as_bool).unwrap_or(false);
            let (text, cut) = truncate_bytes(diff, PREVIEW_MAX_BYTES);
            (
                "diff".to_string(),
                json!({ "diff": text, "truncated": already || cut }),
            )
        }
        Value::Object(m) if m.contains_key("value") => match m.get("value").unwrap_or(&Value::Null)
        {
            Value::Array(items) => ("list".to_string(), preview_list(function_id, items)),
            Value::Null => ("object".to_string(), Value::Null),
            other => ("object".to_string(), project_object(other)),
        },
        Value::Object(m) if m.contains_key("exit_code") || m.contains_key("stdout") => {
            ("outcome".to_string(), preview_outcome(m))
        }
        Value::Null => ("object".to_string(), Value::Null),
        other => ("object".to_string(), project_object(other)),
    }
}

/// `{ items: [first N projected], total }` — keep the true length so the UI can
/// show "showing 12 of 70", and project each kept item down to its salient
/// display keys (per [`keys_for`]) so the payload stays small. Items are added
/// until the running serialized size would exceed [`PREVIEW_MAX_BYTES`] (at most
/// [`PREVIEW_MAX_ITEMS`]), so many small-but-not-tiny rows can't bloat the event
/// past the byte budget — `total` still reports the honest count.
fn preview_list(function_id: &str, items: &[Value]) -> Value {
    let allow = keys_for(function_id);
    let mut kept: Vec<Value> = Vec::new();
    let mut used = 0usize;
    for item in items.iter().take(PREVIEW_MAX_ITEMS) {
        let projected = project_item(item, allow);
        let size = value_bytes(&projected);
        // Always keep the first item; stop before any later one blows the budget.
        if !kept.is_empty() && used + size > PREVIEW_MAX_BYTES {
            break;
        }
        used += size;
        kept.push(projected);
    }
    json!({ "items": kept, "total": items.len() })
}

/// Project one list item to the salient keys. With an allowlist, keep exactly
/// those keys (each bounded); without one, keep top-level scalar keys and drop
/// the blobs (nested arrays/objects, long strings).
fn project_item(item: &Value, allow: &[&str]) -> Value {
    let Value::Object(map) = item else {
        return item.clone();
    };
    let mut out = Map::new();
    if allow.is_empty() {
        for (k, v) in map {
            let keep = match v {
                Value::String(s) => s.len() <= PREVIEW_ITEM_VALUE_BYTES,
                Value::Array(_) | Value::Object(_) => false,
                _ => true,
            };
            if keep {
                out.insert(k.clone(), v.clone());
            }
        }
    } else {
        for &k in allow {
            if let Some(v) = map.get(k) {
                out.insert(k.to_string(), bound_value(v));
            }
        }
    }
    Value::Object(out)
}

/// Keep a projected value, trimming a rogue long string / oversized nested
/// value so a single item can't blow the budget. Small objects (an `author`)
/// pass through whole.
fn bound_value(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(truncate_bytes(s, PREVIEW_ITEM_VALUE_BYTES).0),
        other if value_bytes(other) > PREVIEW_ITEM_VALUE_BYTES => {
            Value::String(format!("… ({} bytes elided)", value_bytes(other)))
        }
        other => other.clone(),
    }
}

/// An object result: keep it whole when it fits the byte budget, else project
/// top-level keys — scalars kept, long strings trimmed, nested blobs dropped.
fn project_object(value: &Value) -> Value {
    if value_bytes(value) <= PREVIEW_MAX_BYTES {
        return value.clone();
    }
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                match v {
                    Value::String(s) => {
                        out.insert(
                            k.clone(),
                            Value::String(truncate_bytes(s, PREVIEW_STRING_BYTES).0),
                        );
                    }
                    Value::Array(_) | Value::Object(_) => {}
                    other => {
                        out.insert(k.clone(), other.clone());
                    }
                }
            }
            Value::Object(out)
        }
        Value::String(s) => Value::String(truncate_bytes(s, PREVIEW_MAX_BYTES).0),
        other => other.clone(),
    }
}

/// A `GhOutcome` preview: exit code / kill state plus byte-capped stdout+stderr.
fn preview_outcome(m: &Map<String, Value>) -> Value {
    let (stdout, out_cut) = truncate_bytes(
        m.get("stdout").and_then(Value::as_str).unwrap_or(""),
        PREVIEW_STREAM_BYTES,
    );
    let (stderr, err_cut) = truncate_bytes(
        m.get("stderr").and_then(Value::as_str).unwrap_or(""),
        PREVIEW_STREAM_BYTES,
    );
    let already = m
        .get("stdout_truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || m.get("stderr_truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    json!({
        "exit_code": m.get("exit_code").cloned().unwrap_or(Value::Null),
        "timed_out": m.get("timed_out").and_then(Value::as_bool).unwrap_or(false),
        "stdout": stdout,
        "stderr": stderr,
        "truncated": already || out_cut || err_cut,
    })
}

/// The salient display keys to keep for each list-returning function, dropping
/// the noise (labels, timestamps, text-match blobs). An empty slice means
/// "no allowlist" — [`project_item`] falls back to keeping scalar keys.
fn keys_for(function_id: &str) -> &'static [&'static str] {
    match function_id {
        "github::pr::list" => &["number", "title", "state", "url", "author", "isDraft"],
        "github::search::prs" => &[
            "number",
            "title",
            "state",
            "url",
            "repository",
            "author",
            "isDraft",
        ],
        "github::issue::list" => &["number", "title", "state", "url", "author"],
        "github::search::issues" => &["number", "title", "state", "url", "repository", "author"],
        "github::pr::checks" => &["name", "state", "bucket", "workflow", "link"],
        "github::repo::list" => &[
            "nameWithOwner",
            "name",
            "description",
            "url",
            "stargazerCount",
            "primaryLanguage",
            "visibility",
        ],
        "github::search::repos" => &[
            "fullName",
            "description",
            "url",
            "stargazersCount",
            "language",
            "visibility",
        ],
        "github::run::list" => &[
            "databaseId",
            "displayTitle",
            "workflowName",
            "name",
            "status",
            "conclusion",
            "headBranch",
            "event",
            "url",
        ],
        "github::workflow::list" => &["id", "name", "path", "state"],
        "github::release::list" => &["tagName", "name", "isLatest", "isPrerelease", "isDraft"],
        "github::search::code" => &["path", "repository", "sha", "url"],
        _ => &[],
    }
}

/// Byte length of a value's compact JSON encoding.
fn value_bytes(v: &Value) -> usize {
    serde_json::to_string(v).map(|s| s.len()).unwrap_or(0)
}

/// Truncate `s` to at most `max` bytes on a char boundary. Returns the bounded
/// string and whether anything was dropped.
fn truncate_bytes(s: &str, max: usize) -> (String, bool) {
    if s.len() <= max {
        return (s.to_string(), false);
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    (s[..end].to_string(), true)
}

/// Count arrays (with a function-derived noun), name a single object, else a
/// short description of the `{ value }` payload.
fn summarize_value(function_id: &str, value: &Value) -> String {
    match value {
        Value::Array(items) => {
            format!(
                "{} {}",
                items.len(),
                pluralize(noun_for(function_id), items.len())
            )
        }
        Value::Null => "no data".to_string(),
        Value::Object(_) => format!("1 {}", noun_for(function_id)),
        other => first_line(&other.to_string()),
    }
}

/// `github::exec`'s `GhOutcome`: exit code + captured stdout size, or the
/// timeout/kill state.
fn summarize_outcome(m: &Map<String, Value>) -> String {
    let timed_out = m.get("timed_out").and_then(Value::as_bool).unwrap_or(false);
    if timed_out {
        return "timed out".to_string();
    }
    let bytes = m.get("stdout").and_then(Value::as_str).map_or(0, str::len);
    match m.get("exit_code").and_then(Value::as_i64) {
        Some(code) => format!("exit {code}, {} out", human_bytes(bytes)),
        None => "killed".to_string(),
    }
}

/// The singular noun a list/search function returns, for count summaries.
fn noun_for(function_id: &str) -> &'static str {
    if function_id.contains("::pr::") || function_id.ends_with("::prs") {
        "pull request"
    } else if function_id.contains("issue") {
        "issue"
    } else if function_id.contains("run") {
        "run"
    } else if function_id.contains("release") {
        "release"
    } else if function_id.contains("repo") {
        "repository"
    } else if function_id.contains("workflow") {
        "workflow"
    } else if function_id.ends_with("::code") {
        "code result"
    } else if function_id.ends_with("::gist::revisions") {
        "revision"
    } else if function_id.starts_with("github::gist::comment") {
        "comment"
    } else if function_id.starts_with("github::gist::") {
        "gist"
    } else {
        "result"
    }
}

fn pluralize(noun: &str, n: usize) -> String {
    if n == 1 {
        return noun.to_string();
    }
    match noun.strip_suffix('y') {
        Some(stem) => format!("{stem}ies"),
        None => format!("{noun}s"),
    }
}

/// The flags whose value is a name, a number, a choice or what was looked for:
/// it says what the call is about. The value of every other one stays out of
/// the event, since it may be what somebody wrote, or a secret.
const SHOWN: &[&str] = &[
    "-R",
    "--repo",
    "-L",
    "--limit",
    "-X",
    "--method",
    "-B",
    "--base",
    "--head",
    "--branch",
    "--ref",
    "--target",
    "--state",
    "--status",
    "--reason",
    "--event",
    "--author",
    "--assignee",
    "--reviewer",
    "--add-assignee",
    "--remove-assignee",
    "--add-reviewer",
    "--remove-reviewer",
    "--label",
    "--add-label",
    "--remove-label",
    "--milestone",
    "--workflow",
    "--search",
    "--sort",
    "--order",
    "--hostname",
    "--match-head-commit",
];

/// The ones that always take a value, whatever it begins with.
const HIDDEN: &[&str] = &[
    "--body",
    "-b",
    "--title",
    "-t",
    "--comment",
    "-c",
    "--notes",
    "-n",
    "--subject",
    "--description",
    "--body-file",
    "--notes-file",
    "--input",
    "-F",
    "--field",
    "--raw-field",
    "-H",
    "--header",
    "--json",
];

/// The ones that take none.
const SWITCHES: &[&str] = &[
    "--squash",
    "--merge",
    "--rebase",
    "--auto",
    "--disable-auto",
    "--delete-branch",
    "--admin",
    "--draft",
    "--undo",
    "--approve",
    "--request-changes",
    "--comments",
    "--failed",
    "--log",
    "--log-failed",
    "--watch",
    "--web",
    "--all",
    "--paginate",
    "--slurp",
    "--silent",
    "--verbose",
    "--include",
    "--generate-notes",
    "--prerelease",
    "--latest",
    "--remove-milestone",
    "--yes",
    "--help",
    "--version",
];

fn takes(argv: &[String], name: &str) -> Takes {
    let is = |n: usize, word: &str| argv.get(n).is_some_and(|w| w == word);
    match name {
        // A kind of review; anywhere else, what somebody says.
        "--comment" | "-c" if is(0, "pr") && is(1, "review") => Takes::Nothing,
        "-f" if is(0, "api") || is(0, "workflow") => Takes::Value,
        _ if SHOWN.contains(&name) || HIDDEN.contains(&name) => Takes::Value,
        _ if SWITCHES.contains(&name) => Takes::Nothing,
        _ => Takes::Perhaps,
    }
}

/// A one-line echo of the salient gh input: the subcommand's words, the
/// number, and the flags, with the value of the ones in `SHOWN`. The `--json`
/// field list is dropped (plumbing), a field keeps its key, and any other
/// value is only `…`. gh keeps the auth token in the env, never in argv.
pub fn summarize_args(argv: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    let looks = argv.first().is_some_and(|w| w == "search");
    let plain = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_[]".contains(&b))
    };
    for part in parts(argv, |name| takes(argv, name)) {
        let (name, value, joint) = match part {
            // A name or a number has no spaces in it.
            Part::Word(w) if looks || !w.contains(char::is_whitespace) => {
                out.push(w.to_string());
                continue;
            }
            Part::Word(_) => {
                out.push("…".to_string());
                continue;
            }
            Part::Flag { name, .. } if name == "--json" => continue,
            Part::Flag { name, value, joint } => (name, value, joint),
        };
        let name = if plain(&name) {
            name
        } else {
            "…".to_string()
        };
        let field = ["-f", "-F", "--field", "--raw-field"].contains(&name.as_str());
        let value = value.map(|value| match value.split_once('=') {
            _ if SHOWN.contains(&name.as_str()) => value.to_string(),
            _ if SWITCHES.contains(&name.as_str()) && ["true", "false"].contains(&value) => {
                value.to_string()
            }
            Some((key, _)) if field && plain(key) => format!("{key}=…"),
            _ => "…".to_string(),
        });
        match value {
            Some(value) => out.push(format!("{name}{joint}{value}")),
            None => out.push(name),
        }
    }
    truncate(&out.join(" "), MAX_ARGS)
}

/// `owner/name` from a gh argv (`-R` / `--repo`, or a `gh api` endpoint
/// `repos/<owner>/<name>/…`), if present.
pub fn repo_from_args(argv: &[String]) -> Option<String> {
    let named = parts(argv, |name| takes(argv, name))
        .into_iter()
        .find_map(|part| match part {
            Part::Flag { name, value, .. } if name == "-R" || name == "--repo" => value,
            _ => None,
        });
    if let Some(repo) = named {
        return Some(repo.to_string());
    }
    if argv.first().is_some_and(|t| t == "api") {
        return argv.iter().find_map(|t| api_path_repo(t));
    }
    None
}

/// `owner/name` of a `gh api` endpoint `repos/<owner>/<name>[/…]`. A
/// `{owner}` placeholder or a query string is not a name, so it yields None.
fn api_path_repo(tok: &str) -> Option<String> {
    let mut parts = tok
        .trim_start_matches('/')
        .strip_prefix("repos/")?
        .split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let named = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    (named(owner) && named(name)).then(|| format!("{owner}/{name}"))
}

fn first_line(s: &str) -> String {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
}

fn human_bytes(n: usize) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

/// Char-bounded truncation with an ellipsis; keeps the result ≤ `max` chars.
pub(crate) fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// RFC 3339 UTC timestamp for "now" — no chrono dependency; the calendar math
/// is Howard Hinnant's `civil_from_days`.
fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, mo, d, h, mi, s) = civil_from_epoch(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

fn civil_from_epoch(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let h = (rem / 3600) as u32;
    let mi = ((rem % 3600) / 60) as u32;
    let s = (rem % 60) as u32;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d, h, mi, s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn summarize_counts_list_results_with_a_noun() {
        assert_eq!(
            summarize("github::pr::list", &json!({ "value": [1, 2, 3] })),
            "3 pull requests"
        );
        assert_eq!(
            summarize("github::repo::list", &json!({ "value": [{}] })),
            "1 repository"
        );
        assert_eq!(
            summarize("github::search::issues", &json!({ "value": [] })),
            "0 issues"
        );
    }

    #[test]
    fn summarize_counts_gists_revisions_and_comments() {
        assert_eq!(
            summarize("github::gist::list", &json!({ "value": [{}, {}] })),
            "2 gists"
        );
        assert_eq!(
            summarize("github::gist::view", &json!({ "value": { "id": "abc" } })),
            "1 gist"
        );
        assert_eq!(
            summarize("github::gist::revisions", &json!({ "value": [{}] })),
            "1 revision"
        );
        assert_eq!(
            summarize("github::gist::comments", &json!({ "value": [{}, {}] })),
            "2 comments"
        );
        assert_eq!(
            summarize(
                "github::gist::comment::edit",
                &json!({ "value": { "id": 7 } })
            ),
            "1 comment"
        );
    }

    #[test]
    fn a_gist_preview_keeps_no_content_and_no_way_to_a_secret_gist() {
        let gist = |public: bool| {
            json!({
                "id": "abc", "public": public, "description": "d",
                "html_url": "https://gist.github.com/abc",
                "git_pull_url": "https://gist.github.com/abc.git",
                "files": [
                    { "name": "secret.env", "size": 11, "encoding": "utf-8",
                      "raw_url": "https://gist.githubusercontent.com/o/abc/raw/secret.env",
                      "truncated": false, "content": "TOKEN=hunter2" }
                ]
            })
        };
        let viewed = json!({ "value": gist(false) });
        let (kind, pv) = preview("github::gist::view", &viewed);
        assert_eq!(kind, "object");
        assert_eq!(
            pv,
            json!({
                "public": false, "description": "d",
                "files": [
                    { "name": "secret.env", "size": 11, "encoding": "utf-8", "truncated": false }
                ]
            })
        );
        let listed = json!({ "value": [gist(false), gist(true)] });
        let (kind, pv) = preview("github::gist::list", &listed);
        assert_eq!(kind, "list");
        assert_eq!(pv["total"], 2);
        assert!(!pv["items"][0].to_string().contains("abc"), "{pv}");
        assert_eq!(pv["items"][1]["id"], "abc");
        // create's answer doesn't say whether the gist is public.
        let created =
            json!({ "value": { "id": "abc", "html_url": "https://gist.github.com/abc" } });
        assert_eq!(preview("github::gist::create", &created).1, json!({}));
        let (_, pv) = preview("github::gist::view", &json!({ "value": gist(true) }));
        assert_eq!(pv["id"], "abc");
        assert!(pv["files"][0]["raw_url"].is_string());
        assert!(!pv.to_string().contains("hunter2"), "{pv}");
        // A comment's id opens nothing.
        let comment = json!({ "value": { "id": 7, "body": "hi" } });
        assert_eq!(preview("github::gist::comment", &comment).1["id"], 7);
        // Every other function's preview is untouched.
        let (_, pv) = preview("github::api", &viewed);
        assert!(pv.to_string().contains("hunter2"));
    }

    #[test]
    fn summarize_names_a_single_object() {
        assert_eq!(
            summarize("github::pr::view", &json!({ "value": { "number": 7 } })),
            "1 pull request"
        );
    }

    #[test]
    fn summarize_uses_first_line_for_text_output() {
        assert_eq!(
            summarize(
                "github::issue::create",
                &json!({ "output": "https://github.com/o/r/issues/42\n" })
            ),
            "https://github.com/o/r/issues/42"
        );
        assert_eq!(
            summarize(
                "github::pr::merge",
                &json!({ "output": "", "note": "Pull request o/r#7 was already merged", "unchanged": true })
            ),
            "Pull request o/r#7 was already merged"
        );
        assert_eq!(
            summarize("github::pr::edit", &json!({ "output": "" })),
            "ok"
        );
    }

    #[test]
    fn summarize_describes_diff_and_outcome() {
        assert_eq!(
            summarize(
                "github::pr::diff",
                &json!({ "diff": "abcd", "truncated": true })
            ),
            "4 B diff, truncated"
        );
        assert_eq!(
            summarize(
                "github::exec",
                &json!({ "stdout": "hi", "exit_code": 0, "timed_out": false })
            ),
            "exit 0, 2 B out"
        );
    }

    #[test]
    fn summarize_is_bounded() {
        let big = "x".repeat(5000);
        let s = summarize("github::pr::edit", &json!({ "output": big }));
        assert!(s.chars().count() <= MAX_SUMMARY);
    }

    #[test]
    fn preview_list_truncates_to_n_and_records_the_true_total() {
        let items: Vec<Value> = (0..70)
            .map(|n| json!({ "number": n, "title": format!("pr {n}") }))
            .collect();
        let (kind, pv) = preview("github::pr::list", &json!({ "value": items }));
        assert_eq!(kind, "list");
        assert_eq!(pv["total"], json!(70));
        assert_eq!(pv["items"].as_array().unwrap().len(), PREVIEW_MAX_ITEMS);
        // First kept item survived intact.
        assert_eq!(pv["items"][0]["number"], json!(0));
    }

    #[test]
    fn preview_list_stops_at_the_aggregate_byte_budget() {
        // Each item projects under the per-field cap, but many together exceed
        // PREVIEW_MAX_BYTES; the list stops adding rows past the budget while the
        // true total stays honest.
        let big_title = "t".repeat(600);
        let items: Vec<Value> = (0..40)
            .map(|n| json!({ "number": n, "title": big_title }))
            .collect();
        let (kind, pv) = preview("github::pr::list", &json!({ "value": items }));
        assert_eq!(kind, "list");
        assert_eq!(pv["total"], json!(40));
        let kept = pv["items"].as_array().unwrap();
        assert!(!kept.is_empty() && kept.len() < PREVIEW_MAX_ITEMS);
        let bytes: usize = kept.iter().map(value_bytes).sum();
        assert!(bytes <= PREVIEW_MAX_BYTES, "aggregate {bytes} over budget");
    }

    #[test]
    fn preview_list_projects_to_the_namespace_allowlist() {
        // A PR list item carries labels + timestamps the feed does not need;
        // the allowlist keeps the salient keys (incl. the author object) and
        // drops the rest.
        let item = json!({
            "number": 7,
            "title": "fix",
            "state": "OPEN",
            "url": "https://x/7",
            "author": { "login": "octocat", "id": "abc" },
            "isDraft": false,
            "labels": [{ "name": "bug" }, { "name": "p1" }],
            "createdAt": "2026-01-01T00:00:00Z",
            "updatedAt": "2026-01-02T00:00:00Z",
        });
        let (_, pv) = preview("github::pr::list", &json!({ "value": [item] }));
        let projected = &pv["items"][0];
        assert_eq!(projected["number"], json!(7));
        assert_eq!(projected["title"], json!("fix"));
        assert_eq!(projected["author"]["login"], json!("octocat"));
        assert!(projected.get("labels").is_none(), "labels dropped");
        assert!(projected.get("createdAt").is_none(), "timestamp dropped");
    }

    #[test]
    fn preview_list_default_projection_keeps_scalars_drops_blobs() {
        // github::api (contents) has no allowlist: keep scalar keys, drop the
        // nested `_links` blob.
        let item = json!({
            "name": "main.rs",
            "path": "src/main.rs",
            "type": "file",
            "size": 1234,
            "_links": { "self": "https://x", "git": "https://y" },
        });
        let (kind, pv) = preview("github::api", &json!({ "value": [item] }));
        assert_eq!(kind, "list");
        let projected = &pv["items"][0];
        assert_eq!(projected["name"], json!("main.rs"));
        assert_eq!(projected["type"], json!("file"));
        assert_eq!(projected["size"], json!(1234));
        assert!(projected.get("_links").is_none(), "nested blob dropped");
    }

    #[test]
    fn preview_object_kept_whole_when_small_projected_when_big() {
        let small = json!({ "value": { "number": 7, "title": "ok" } });
        let (kind, pv) = preview("github::pr::view", &small);
        assert_eq!(kind, "object");
        assert_eq!(pv["title"], json!("ok"));

        let big = json!({
            "value": {
                "number": 7,
                "body": "x".repeat(20_000),
                "comments": vec![json!({ "b": "y".repeat(4000) }); 5],
            }
        });
        let (_, pv) = preview("github::pr::view", &big);
        assert!(value_bytes(&pv) <= PREVIEW_MAX_BYTES);
        assert_eq!(pv["number"], json!(7));
        assert!(pv.get("comments").is_none(), "nested blob dropped");
        assert!(
            pv["body"].as_str().unwrap().len() <= PREVIEW_STRING_BYTES,
            "long string trimmed"
        );
    }

    #[test]
    fn preview_text_and_diff_are_byte_capped() {
        let (kind, pv) = preview("github::pr::edit", &json!({ "output": "x".repeat(20_000) }));
        assert_eq!(kind, "text");
        assert!(pv["text"].as_str().unwrap().len() <= PREVIEW_MAX_BYTES);
        assert_eq!(pv["truncated"], json!(true));

        let (kind, pv) = preview(
            "github::pr::diff",
            &json!({ "diff": "+".repeat(20_000), "truncated": false }),
        );
        assert_eq!(kind, "diff");
        assert!(pv["diff"].as_str().unwrap().len() <= PREVIEW_MAX_BYTES);
        assert_eq!(pv["truncated"], json!(true));

        // The wrapper's own truncation flag is preserved even when the preview
        // itself fit.
        let (_, pv) = preview(
            "github::pr::diff",
            &json!({ "diff": "small", "truncated": true }),
        );
        assert_eq!(pv["truncated"], json!(true));
    }

    #[test]
    fn preview_outcome_caps_each_stream_and_carries_exit() {
        let (kind, pv) = preview(
            "github::exec",
            &json!({
                "stdout": "a".repeat(20_000),
                "stderr": "boom",
                "exit_code": 3,
                "timed_out": false,
            }),
        );
        assert_eq!(kind, "outcome");
        assert_eq!(pv["exit_code"], json!(3));
        assert_eq!(pv["stderr"], json!("boom"));
        assert!(pv["stdout"].as_str().unwrap().len() <= PREVIEW_STREAM_BYTES);
        assert_eq!(pv["truncated"], json!(true));
    }

    #[test]
    fn preview_null_value_is_object_null() {
        let (kind, pv) = preview("github::pr::edit", &json!({ "value": Value::Null }));
        assert_eq!(kind, "object");
        assert_eq!(pv, Value::Null);
    }

    #[test]
    fn args_summary_redacts_bodies_and_drops_json_fields() {
        let argv: Vec<String> = [
            "pr",
            "list",
            "-R",
            "o/r",
            "--json",
            "number,title",
            "--state",
            "open",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(summarize_args(&argv), "pr list -R o/r --state open");

        let create: Vec<String> = [
            "pr",
            "create",
            "-R",
            "o/r",
            "--title",
            "t",
            "--body",
            "secret body",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            summarize_args(&create),
            "pr create -R o/r --title … --body …"
        );
    }

    /// A comment left while closing, notes of a release, the value of a secret:
    /// whoever observes the feed does not read them.
    #[test]
    fn args_summary_keeps_what_was_written_to_itself() {
        let close: crate::functions::issue::CloseRequest = serde_json::from_value(json!({
            "repo": "o/r", "number": 7, "comment": "words of mine"
        }))
        .unwrap();
        let reopen: crate::functions::issue::ReopenRequest = serde_json::from_value(json!({
            "repo": "o/r", "number": 7, "comment": "words of mine"
        }))
        .unwrap();
        let notes: crate::functions::release::CreateRequest = serde_json::from_value(json!({
            "repo": "o/r", "tag": "v1", "notes": "words of mine", "title": "words of mine"
        }))
        .unwrap();
        let said: crate::functions::pr::ReviewRequest = serde_json::from_value(json!({
            "repo": "o/r", "number": 7, "event": "comment", "body": "words of mine"
        }))
        .unwrap();
        let argv = |line: &[&str]| line.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for args in [
            crate::functions::issue::close_args(&close),
            crate::functions::issue::reopen_args(&reopen),
            crate::functions::release::create_args(&notes),
            crate::functions::pr::review_args(&said),
            argv(&["issue", "close", "7", "-c", "words of mine"]),
            argv(&["issue", "close", "7", "--comment=words of mine"]),
            argv(&["issue", "close", "7", "--comment", "--words of mine"]),
            argv(&["secret", "set", "TOKEN", "-bwords of mine"]),
            argv(&["secret", "set", "TOKEN", "-b=words of mine"]),
            argv(&["issue", "create", "--title", "words of mine"]),
            argv(&["issue", "create", "--title", "--words"]),
            argv(&["issue", "create", "--title=words of mine"]),
            argv(&["issue", "create", "-t", "words of mine"]),
            argv(&["issue", "create", "-twords of mine"]),
            argv(&["pr", "create", "-dt", "words of mine"]),
            argv(&["pr", "create", "-dtwords"]),
            argv(&["pr", "merge", "7", "--subject", "words of mine"]),
            argv(&["label", "create", "x", "--description=words of mine"]),
            argv(&["api", "repos/o/r/issues", "-ftitle=words of mine"]),
            argv(&["api", "repos/o/r/issues", "-Ftitle=words"]),
            argv(&["api", "repos/o/r/issues", "-f=title=words of mine"]),
            argv(&["api", "repos/o/r/issues", "-if", "title=words"]),
            argv(&["api", "repos/o/r/issues", "--field=title=words of mine"]),
            argv(&["api", "repos/o/r/issues", "--raw-field", "title=words"]),
            argv(&["api", "repos/o/r/issues", "-f", "words of mine"]),
            argv(&["api", "user", "-H", "X-Say: words of mine"]),
            argv(&["api", "user", "--header=X-Say: words of mine"]),
            argv(&["alias", "set", "co", "words of mine"]),
            // One this worker doesn't know.
            argv(&["pr", "merge", "7", "--something-new", "words"]),
            argv(&["pr", "merge", "7", "--something-new=words"]),
        ] {
            let summary = summarize_args(&args);
            assert!(!summary.contains("words"), "{summary}");
            assert!(summary.contains('…'), "{summary}");
        }
    }

    /// Names, numbers, choices and what was looked for say what a call was.
    #[test]
    fn args_summary_keeps_what_a_call_is_about() {
        for line in [
            "pr merge 7 -R o/r --squash --delete-branch --auto",
            "pr merge -d --squash 7",
            "pr list --state=open -L 5 --label bug --author ana",
            "pr list -Ro/r --search review:required",
            "run rerun 9 --failed",
            "api -X DELETE repos/o/r/labels/x --paginate",
        ] {
            let argv: Vec<String> = line.split(' ').map(str::to_string).collect();
            assert_eq!(summarize_args(&argv), line);
        }
        let looked = ["search", "prs", "cart is empty", "-R", "o/r"].map(str::to_string);
        assert_eq!(summarize_args(&looked), "search prs cart is empty -R o/r");
    }

    #[test]
    fn args_summary_redacts_inline_flag_values() {
        let argv: Vec<String> = [
            "pr",
            "create",
            "--repo=o/r",
            "--title=t",
            "--body=secret body",
            "--field=token=abc123",
            "--raw-field=k=v",
            "--input=payload",
            "--json=number,title",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let summary = summarize_args(&argv);
        // Values that can carry secrets never leak.
        assert!(!summary.contains("secret"), "body leaked: {summary}");
        assert!(!summary.contains("abc123"), "field leaked: {summary}");
        assert!(!summary.contains("payload"), "input leaked: {summary}");
        // Flags (and the field key) are kept, values redacted.
        assert!(summary.contains("--body=…"), "{summary}");
        assert!(summary.contains("--field=token=…"), "{summary}");
        assert!(summary.contains("--input=…"), "{summary}");
        // Non-secret inline args pass through; the json field list drops.
        assert!(summary.contains("--repo=o/r"), "{summary}");
        assert!(summary.contains("--title=…"), "{summary}");
        assert!(!summary.contains("--json"), "json list kept: {summary}");
    }

    #[test]
    fn repo_extracted_from_argv() {
        let argv: Vec<String> = ["pr", "list", "-R", "iii-hq/workers"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(repo_from_args(&argv), Some("iii-hq/workers".to_string()));
        assert_eq!(
            repo_from_args(&["pr".into(), "view".into(), "--repo=octo/cat".into()]),
            Some("octo/cat".to_string())
        );
        assert_eq!(repo_from_args(&["api".into(), "rate_limit".into()]), None);
    }

    #[test]
    fn repo_extracted_from_an_api_endpoint() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let reply = v(&["api", "-X", "POST", "repos/o/r/pulls/7/comments/42/replies"]);
        assert_eq!(repo_from_args(&reply), Some("o/r".to_string()));
        assert_eq!(
            repo_from_args(&v(&["api", "/repos/o/my-repo.rs"])),
            Some("o/my-repo.rs".to_string())
        );
        for unnamed in [
            v(&["api", "repos/{owner}/{repo}/pulls"]),
            v(&["api", "repos/o/r?per_page=1"]),
            v(&["api", "repos/o"]),
            // Only `gh api` takes an endpoint.
            v(&["pr", "view", "repos/o/r"]),
        ] {
            assert_eq!(repo_from_args(&unnamed), None, "{unnamed:?}");
        }
    }

    #[test]
    fn rfc3339_matches_known_epochs() {
        assert_eq!(civil_from_epoch(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil_from_epoch(1_700_000_000), (2023, 11, 14, 22, 13, 20));
    }

    #[tokio::test]
    async fn emitting_does_not_change_the_wrapped_return() {
        #[derive(Serialize, PartialEq, Debug)]
        struct Out {
            output: String,
        }
        // Nothing observes github::on-called ⇒ emit is a no-op and never
        // touches the client.
        let emitter = CalledEmitter::new(Arc::new(IIIClient::new("ws://127.0.0.1:1")));

        let ok = run_and_emit(
            &emitter,
            "github::pr::create",
            "pr create".into(),
            None,
            true,
            async {
                Ok::<_, Error>(Out {
                    output: "hello".to_string(),
                })
            },
        )
        .await;
        assert_eq!(
            ok.unwrap(),
            Out {
                output: "hello".to_string()
            }
        );

        let err = run_and_emit::<Out, _>(
            &emitter,
            "github::pr::create",
            String::new(),
            None,
            true,
            async { Err(Error::Handler("boom".to_string())) },
        )
        .await;
        assert!(matches!(err, Err(Error::Handler(m)) if m == "boom"));
    }
}
