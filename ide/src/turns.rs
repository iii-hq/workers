//! Durable per-session change history.
//!
//! The console's review pane learned about an agent's edits from two live-only
//! channels: the `shell::on-changed` watcher, which carries no session, and the
//! harness turn events, which only reach a page that is open at the time. A
//! chat reopened later had nothing to show. This module records every write
//! that crosses the bus through a shell or coder function, tagged with the
//! session and turn the harness hook envelope names, and stores it in the
//! `state` worker before anything else happens, so a surface that opens after
//! the work can still ask what a session did.
//!
//! Two harness hooks do the work. `on-pre-call` reads the file the call is
//! about to change and keeps that pre-image aside; `on-post-call` records the
//! change together with it. Both are advisory and fail open: a viewer must
//! never be able to block a write. Writes that bypass these functions (a
//! `sed -i` through `shell::exec`, a formatter) are not seen here.
//!
//! Storage is this worker's own data directory, never the state worker: one
//! small JSON record per session (paths, kinds, revisions) and a
//! content-addressed blob store for pre-image bodies, shared across turns and
//! sessions and pruned oldest-first past a byte cap, so history cannot grow
//! into the engine's state.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use iii_sdk::errors::Error;
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::observed::{Delivered, delivered_event};
use tokio::sync::Mutex;

use crate::code::functions::create_file::content_revision;
use crate::config::TurnsConfig;
use crate::filesystem_access::{OwnFiles, own_files_refusal};
use crate::turn_snapshot::{Body, Side, SnapshotRepo, ref_name, rel_under};

mod maintenance;

const PRE_HOOK_FN_ID: &str = "shell::turns::on-pre-call";
const POST_HOOK_FN_ID: &str = "shell::turns::on-post-call";
const STARTED_FN_ID: &str = "shell::turns::on-turn-started";
const COMPLETED_FN_ID: &str = "shell::turns::on-turn-completed";
const ADOPT_ROOT_FN_ID: &str = "shell::turns::adopt-root";
const PRE_TURN_FN_ID: &str = "shell::turns::on-pre-turn";
const POST_TURN_FN_ID: &str = "shell::turns::on-post-turn";
/// A cold snapshot hashes every file under the root once; a large tree
/// takes a while the first time. Fail-open either way.
const SNAPSHOT_TIMEOUT_MS: u64 = 60_000;
// Every shell call is hooked, not only the file verbs: calls that name no
// paths (`shell::exec`, pty writes) still tell the observer which
// session, turn and root are live so the workspace watch can start.
const HOOK_FUNCTIONS: &[&str] = &["shell::*", "coder::*"];
const HOOK_TIMEOUT_MS: u64 = 3_000;

/// The longest turn title kept, in characters (a cut on a char boundary).
const TURN_TITLE_MAX_CHARS: usize = 120;

pub const MAX_TURNS_PER_SESSION: usize = 40;
/// Files one turn records. A file a call wrote is left out only once calls
/// alone have filled this: what the workspace watch saw before (a big folder
/// removed) doesn't keep it out. A record holds twice this at most.
pub const MAX_FILES_PER_TURN: usize = 400;
/// The `cause` of a change only the workspace watch saw.
const OBSERVED: &str = "observed";
pub const MAX_PRE_IMAGE_BYTES: usize = 64 * 1024;
/// Bodies inflated into one `shell::turns::get` response.
pub const MAX_RESPONSE_BODY_BYTES: usize = 1024 * 1024;
/// How long a hooked call's claim on a path outlives the call. Another
/// session's workspace watch on the same root sees that write too, some
/// FSEvents latency plus a coalesce window later; within this long the
/// path is still the caller's, not the watcher's.
pub const CLAIM_TTL_MS: u64 = 2_500;
/// How long a top-level session still counts as working after its last
/// hooked call ended: the window in which a watch can still report writes
/// that call made.
pub const ACTIVITY_GRACE_MS: u64 = 2_000;

/// A session id as a file name: ids made of safe characters stay readable,
/// anything else becomes a digest so no id can escape the directory.
pub fn session_file_stem(session_id: &str) -> String {
    let safe = !session_id.is_empty()
        && session_id.len() <= 128
        && session_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
        && !session_id.starts_with('.');
    if safe {
        session_id.to_string()
    } else {
        format!("h-{:x}", Sha256::digest(session_id.as_bytes()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct PreImage {
    /// `sha256:<hex>` of the bytes before the write; absent when the file
    /// did not exist or could not be read. Doubles as the blob key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// UTF-8 body before the write. Never stored in the record; filled in by
    /// `shell::turns::get` from the blob store, up to `MAX_PRE_IMAGE_BYTES`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// The body was larger than the cap (not kept) or did not fit the
    /// response budget; the revision still identifies it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// A blob for `revision` exists in the store.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stored: bool,
    /// The path did not exist before the call.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct FileRecord {
    /// Absolute path on the host.
    pub path: String,
    /// The session's workspace root at the time, when the harness named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// `created` | `modified` | `deleted` | `moved`.
    pub kind: String,
    /// Function id that made the change.
    pub cause: String,
    pub first_seen: u64,
    pub last_seen: u64,
    /// Set for a `moved` record: where the file came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<PreImage>,
    /// Revision after the last write, when the file could be read back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_revision: Option<String>,
    /// The sub-agent session that made the change, when it was not the
    /// turn's own session. Children's changes are recorded under the turn
    /// of the top-level agent that spawned them, so one turn reads as one
    /// unit of work whoever did the typing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentRef>,
    /// The body after this turn's last write, when a later turn kept it as
    /// its own pre-image. Never stored; filled in by `shell::turns::get`.
    /// Absent means the working copy is the body after this turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<PreImage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct AgentRef {
    pub session_id: String,
    /// The `subagent_display` name the harness stamped, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct TurnRecord {
    pub turn_id: String,
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    /// The first characters of the message that started the turn, from
    /// the harness `turn-started` event; what a timeline calls the turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub files: Vec<FileRecord>,
    /// Trees of the root around the turn (see `turn_snapshot`): where
    /// `shell::turns::get` reads the sides of every file from, hooked or not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<TurnSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct TurnSnapshot {
    /// The canonical root the trees describe.
    pub root: String,
    /// The tree when the turn started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// When `before` was taken, unix ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_at: Option<u64>,
    /// The tree when the turn ended; absent while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// When `after` was taken. A file the turn was still gaining after
    /// that (a sub-agent at work past its parent's end) is not in the
    /// tree; its after side is the working copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Default)]
pub struct SessionRecord {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub turns: Vec<TurnRecord>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct HookCall {
    #[serde(default)]
    pub id: String,
    pub function_id: String,
    #[serde(default)]
    pub arguments: Value,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct HookResult {
    #[serde(default)]
    pub is_error: bool,
    /// The call's return value (`on-post-call` only). `touches` reads the
    /// files `coder::scaffold-worker` wrote from it.
    #[serde(default)]
    pub details: Value,
}

/// The part of the harness hook envelope this module reads. One shape
/// serves every hook point: `call` and `result` are the call hooks'
/// (`result` as `{ is_error, details }`), while the `post_turn` envelope puts the
/// turn's own result under `result`, whatever JSON that is, so that field
/// is read leniently rather than typed.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct HookInput {
    #[serde(default)]
    pub metadata: Option<Value>,
    #[serde(default)]
    pub call: Option<HookCall>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default, deserialize_with = "lenient_hook_result")]
    pub result: Option<HookResult>,
}

/// `{ is_error: true }` reads as a failed call; any other JSON, including
/// the `post_turn` envelope's turn result, reads as not failed.
fn lenient_hook_result<'de, D>(deserializer: D) -> Result<Option<HookResult>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(value.map(|value| HookResult {
        is_error: value
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        details: value.get("details").cloned().unwrap_or_default(),
    }))
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HookOutput {
    pub decision: &'static str,
    /// on-post-call: `{ fs_scope: { root } }` when the call moved the
    /// session into a git worktree (see `worktree_follow`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mutations: Option<Value>,
}

impl HookOutput {
    /// The on-post-call reply; the harness reads `mutations.fs_scope.root`.
    fn moved_to(root: Option<String>) -> Self {
        Self {
            mutations: root.map(|root| json!({ "fs_scope": { "root": root } })),
            ..Self::default()
        }
    }
}

impl Default for HookOutput {
    fn default() -> Self {
        Self {
            decision: "continue",
            mutations: None,
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct TurnEvent {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub turn_id: Option<String>,
    /// First characters of the message that started the turn.
    #[serde(default)]
    pub message_preview: Option<String>,
    /// The spawning turn, for a sub-agent session.
    #[serde(default)]
    pub parent: Option<ParentRef>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ParentRef {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub turn_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Ack {
    pub ok: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Touch {
    pub path: String,
    pub kind: &'static str,
    pub from: Option<String>,
}

/// Every path a call writes, with the change kind. Empty for a read.
/// `shell::exec` is excluded on purpose: argv does not say what it writes.
/// `chmod` is excluded too: it changes mode, not content, so it has no diff.
///
/// The batch verbs matter here. `coder::create-file`/`update-file` carry a
/// `files: [{path}]` array, `coder::move` a `files: [{from, to}]` array,
/// `coder::delete-file` a `paths: []` array, and `shell::fs::sed` a `files`
/// array of path strings (or a single `path`). A one-file assumption would
/// silently drop every file but the first.
///
/// `details` is the call's return value, which only the post-call hook
/// has (the pre-call hook passes `None`). `coder::scaffold-worker` names
/// its files only there, as `files: [{path}]`; before the call its target
/// folder is missing or empty, so there is no pre-image to take.
pub fn touches(call: &HookCall, details: Option<&Value>) -> Vec<Touch> {
    let args = &call.arguments;
    let str_at = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    let one = |kind: &'static str, path: Option<String>, from: Option<String>| {
        path.map(|path| Touch { path, kind, from })
            .into_iter()
            .collect::<Vec<_>>()
    };
    let file_paths = |files: Option<&Value>, kind: &'static str| {
        files
            .and_then(Value::as_array)
            .map(|files| {
                files
                    .iter()
                    .filter_map(|f| str_at(f, "path"))
                    .map(|path| Touch {
                        path,
                        kind,
                        from: None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let string_paths = |value: Option<&Value>, kind: &'static str| {
        value
            .and_then(Value::as_array)
            .map(|paths| {
                paths
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|path| Touch {
                        path: path.to_string(),
                        kind,
                        from: None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    match call.function_id.as_str() {
        "shell::fs::write" => one("modified", str_at(args, "path"), None),
        "shell::fs::rm" => one("deleted", str_at(args, "path"), None),
        "shell::fs::mv" => one(
            "moved",
            str_at(args, "dst").or_else(|| str_at(args, "to")),
            str_at(args, "src").or_else(|| str_at(args, "from")),
        ),
        "shell::fs::sed" => {
            let mut out: Vec<Touch> = string_paths(args.get("files"), "modified");
            if out.is_empty() {
                out = one("modified", str_at(args, "path"), None);
            }
            out
        }
        "coder::create-file" => file_paths(args.get("files"), "created"),
        "coder::update-file" => file_paths(args.get("files"), "modified"),
        "coder::scaffold-worker" => file_paths(details.and_then(|d| d.get("files")), "created"),
        "coder::delete-file" => string_paths(args.get("paths"), "deleted"),
        "coder::move" => args
            .get("files")
            .and_then(Value::as_array)
            .map(|files| {
                files
                    .iter()
                    .filter_map(|f| {
                        str_at(f, "to").map(|path| Touch {
                            path,
                            kind: "moved",
                            from: str_at(f, "from"),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

pub fn session_root(metadata: Option<&Value>) -> Option<String> {
    metadata?
        .get("fs_scope")?
        .get("root")?
        .as_str()
        .map(str::to_string)
}

/// Absolute path for a call argument, relative ones resolved against the
/// session root (or left alone when there is none).
pub fn absolute_path(path: &str, root: Option<&str>) -> String {
    if Path::new(path).is_absolute() {
        return path.to_string();
    }
    match root {
        Some(root) if !root.is_empty() && root != "." => PathBuf::from(root)
            .join(path)
            .to_string_lossy()
            .into_owned(),
        _ => path.to_string(),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn system_time_ms(value: SystemTime) -> Option<u64> {
    value
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_millis() as u64)
}

fn recent_enough(value: Option<u64>, started_at: u64) -> bool {
    value.is_some_and(|value| value.saturating_add(2_000) >= started_at)
}

fn adoptable_project_path(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let ignored = [
        ".git",
        "node_modules",
        "target",
        "dist",
        "build",
        "out",
        "vendor",
        "__pycache__",
    ];
    if relative
        .components()
        .any(|part| ignored.iter().any(|name| part.as_os_str() == *name))
    {
        return false;
    }
    !matches!(
        path.extension().and_then(|extension| extension.to_str()),
        Some(
            "o" | "a"
                | "d"
                | "rlib"
                | "rmeta"
                | "so"
                | "dylib"
                | "dll"
                | "class"
                | "pyc"
                | "wasm"
                | "map"
                | "log"
                | "tmp"
                | "swp"
                | "part"
                | "pid"
                | "sock"
        )
    )
}

fn scan_adopted_project(root: &Path, started_at: u64) -> Vec<(String, String)> {
    struct Candidate {
        path: PathBuf,
        created_at: Option<u64>,
        modified_at: Option<u64>,
    }

    let root_created_at = std::fs::metadata(root)
        .ok()
        .and_then(|metadata| metadata.created().ok())
        .and_then(system_time_ms);
    let mut stack = vec![root.to_path_buf()];
    let mut candidates = Vec::new();
    while let Some(directory) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        let mut entries = entries.flatten().collect::<Vec<_>>();
        entries.sort_by_key(std::fs::DirEntry::path);
        for entry in entries {
            let path = entry.path();
            if !adoptable_project_path(root, &path) {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_dir() {
                stack.push(path);
                continue;
            }
            if !metadata.is_file() || candidates.len() >= MAX_FILES_PER_TURN {
                continue;
            }
            candidates.push(Candidate {
                path,
                created_at: metadata.created().ok().and_then(system_time_ms),
                modified_at: metadata.modified().ok().and_then(system_time_ms),
            });
        }
    }
    let whole_project_is_new = recent_enough(root_created_at, started_at)
        || (!candidates.is_empty()
            && candidates
                .iter()
                .all(|candidate| recent_enough(candidate.modified_at, started_at)));
    candidates
        .into_iter()
        .filter(|candidate| whole_project_is_new || recent_enough(candidate.created_at, started_at))
        .filter_map(|candidate| {
            std::fs::read(&candidate.path).ok().map(|bytes| {
                (
                    candidate.path.to_string_lossy().into_owned(),
                    content_revision(&bytes),
                )
            })
        })
        .collect()
}

struct ReadImage {
    image: PreImage,
    body: Option<Vec<u8>>,
}

async fn read_pre_image(path: &str) -> ReadImage {
    let blank = PreImage {
        revision: None,
        content: None,
        truncated: false,
        stored: false,
        missing: false,
        binary: false,
    };
    match tokio::fs::read(path).await {
        Ok(bytes) => {
            let revision = Some(content_revision(&bytes));
            if std::str::from_utf8(&bytes).is_err() {
                return ReadImage {
                    image: PreImage {
                        revision,
                        binary: true,
                        ..blank
                    },
                    body: None,
                };
            }
            if bytes.len() > MAX_PRE_IMAGE_BYTES {
                return ReadImage {
                    image: PreImage {
                        revision,
                        truncated: true,
                        ..blank
                    },
                    body: None,
                };
            }
            ReadImage {
                image: PreImage { revision, ..blank },
                body: Some(bytes),
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ReadImage {
            image: PreImage {
                missing: true,
                ..blank
            },
            body: None,
        },
        Err(_) => ReadImage {
            image: blank,
            body: None,
        },
    }
}

async fn read_revision(path: &str) -> Option<String> {
    tokio::fs::read(path)
        .await
        .ok()
        .map(|bytes| content_revision(&bytes))
}

/// Fold a change into the turn: one record per path, the first pre-image
/// wins (it is the true "before" for the turn), kinds compose (`created` then
/// `modified` stays `created`; anything then `deleted` is `deleted`).
pub fn record_file(turn: &mut TurnRecord, change: FileRecord) {
    if let Some(existing) = turn.files.iter_mut().find(|f| f.path == change.path) {
        existing.last_seen = change.last_seen;
        existing.cause = change.cause;
        existing.after_revision = change.after_revision;
        existing.kind = match (existing.kind.as_str(), change.kind.as_str()) {
            (_, "deleted") => "deleted".to_string(),
            ("created", _) => "created".to_string(),
            ("deleted", "created") | ("deleted", "modified") => "modified".to_string(),
            (_, next) => next.to_string(),
        };
        if existing.before.is_none() {
            existing.before = change.before;
        }
        if change.from.is_some() {
            existing.from = change.from;
        }
        if existing.agent.is_none() {
            existing.agent = change.agent;
        }
        return;
    }
    let by_calls = turn.files.iter().filter(|f| f.cause != OBSERVED).count();
    if by_calls >= MAX_FILES_PER_TURN {
        return;
    }
    turn.files.push(change);
}

/// Fold a change the workspace watch saw into the turn. Unlike a hooked
/// write there is no pre-image and no function id; when the path is already
/// recorded from a hook, only the freshness and kind move — the hook's
/// cause, pre-image and after-revision are the better record.
pub fn record_observed(
    turn: &mut TurnRecord,
    path: String,
    root: &str,
    kind: &str,
    at: u64,
    agent: Option<AgentRef>,
) {
    if let Some(existing) = turn.files.iter_mut().find(|f| f.path == path) {
        existing.last_seen = at;
        existing.kind = match (existing.kind.as_str(), kind) {
            (_, "deleted") => "deleted".to_string(),
            ("created", _) => "created".to_string(),
            ("deleted", "created") | ("deleted", "modified") => "modified".to_string(),
            (_, next) => next.to_string(),
        };
        return;
    }
    if turn.files.len() >= MAX_FILES_PER_TURN {
        return;
    }
    turn.files.push(FileRecord {
        path,
        root: Some(root.to_string()),
        kind: kind.to_string(),
        cause: OBSERVED.to_string(),
        first_seen: at,
        last_seen: at,
        from: None,
        before: None,
        after_revision: None,
        agent,
        after: None,
    });
}

/// A tree body as the image `shell::turns::get` returns, charged to the
/// response budget.
fn image_from_body(body: &Body, budget: &mut usize) -> PreImage {
    let blank = PreImage {
        revision: None,
        content: None,
        truncated: false,
        stored: false,
        missing: false,
        binary: false,
    };
    match body {
        Body::Missing => PreImage {
            missing: true,
            ..blank
        },
        // Excluded paths are skipped before they get here; either way the
        // body is unknown, never absent.
        Body::TooLarge | Body::Excluded => PreImage {
            truncated: true,
            ..blank
        },
        Body::Bytes(bytes) => {
            let revision = Some(content_revision(bytes));
            match std::str::from_utf8(bytes) {
                Err(_) => PreImage {
                    revision,
                    binary: true,
                    ..blank
                },
                Ok(_) if bytes.len() > *budget => PreImage {
                    revision,
                    truncated: true,
                    ..blank
                },
                Ok(text) => {
                    *budget -= bytes.len();
                    PreImage {
                        revision,
                        content: Some(text.to_string()),
                        ..blank
                    }
                }
            }
        }
    }
}

/// Newest turns win once a session passes its cap.
pub fn enforce_budgets(record: &mut SessionRecord) {
    if record.turns.len() > MAX_TURNS_PER_SESSION {
        let excess = record.turns.len() - MAX_TURNS_PER_SESSION;
        record.turns.drain(0..excess);
    }
}

fn turn_mut<'a>(record: &'a mut SessionRecord, turn_id: &str, at: u64) -> &'a mut TurnRecord {
    if let Some(index) = record.turns.iter().position(|t| t.turn_id == turn_id) {
        return &mut record.turns[index];
    }
    record.turns.push(TurnRecord {
        turn_id: turn_id.to_string(),
        started_at: at,
        ended_at: None,
        title: None,
        snapshot: None,
        files: Vec::new(),
    });
    record.turns.last_mut().expect("just pushed")
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct PendingKey {
    session_id: String,
    turn_id: String,
    path: String,
}

/// The on-disk layout: `sessions/<stem>.json` records and `objects/<hex>`
/// pre-image blobs keyed by the content digest.
pub struct TurnStore {
    dir: PathBuf,
    max_blob_bytes: u64,
    blob_bytes: Mutex<Option<u64>>,
    /// Largest file a turn snapshot takes (`turns.snapshot_max_file_bytes`).
    snapshot_max_file_bytes: u64,
    /// Free space a turn snapshot needs on the store's disk.
    snapshot_min_free_bytes: u64,
}

impl TurnStore {
    pub fn new(dir: PathBuf, max_blob_bytes: u64) -> Self {
        Self {
            dir,
            max_blob_bytes,
            blob_bytes: Mutex::new(None),
            snapshot_max_file_bytes: crate::config::DEFAULT_SNAPSHOT_MAX_FILE_BYTES,
            snapshot_min_free_bytes: crate::turn_snapshot::MIN_FREE_BYTES,
        }
    }

    /// Tests snapshot on whatever disk they run on.
    #[cfg(test)]
    pub fn with_snapshot_min_free_bytes(mut self, bytes: u64) -> Self {
        self.snapshot_min_free_bytes = bytes;
        self
    }

    pub fn with_snapshot_max_file_bytes(mut self, bytes: u64) -> Self {
        self.snapshot_max_file_bytes = bytes;
        self
    }

    fn session_path(&self, session_id: &str) -> PathBuf {
        self.dir
            .join("sessions")
            .join(format!("{}.json", session_file_stem(session_id)))
    }

    fn blob_path(&self, revision: &str) -> Option<PathBuf> {
        let hex = revision.strip_prefix("sha256:")?;
        if hex.len() < 4 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(self.dir.join("objects").join(&hex[..2]).join(hex))
    }

    pub async fn load(&self, session_id: &str) -> Result<SessionRecord, Error> {
        match tokio::fs::read(self.session_path(session_id)).await {
            Ok(bytes) => {
                let mut record: SessionRecord = serde_json::from_slice(&bytes).unwrap_or_default();
                record.session_id = session_id.to_string();
                Ok(record)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(SessionRecord {
                session_id: session_id.to_string(),
                turns: Vec::new(),
            }),
            Err(e) => Err(Error::Handler(format!("turn history read failed: {e}"))),
        }
    }

    pub async fn store(&self, record: &SessionRecord) -> Result<(), Error> {
        let path = self.session_path(&record.session_id);
        let io = |e: std::io::Error| Error::Handler(format!("turn history write failed: {e}"));
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(io)?;
        }
        let tmp = path.with_extension("json.tmp");
        let bytes = serde_json::to_vec(record).map_err(|e| Error::Handler(e.to_string()))?;
        tokio::fs::write(&tmp, bytes).await.map_err(io)?;
        tokio::fs::rename(&tmp, &path).await.map_err(io)
    }

    /// Keep a body under its digest; a body already present is not rewritten.
    pub async fn put_blob(&self, revision: &str, body: &[u8]) -> bool {
        let Some(path) = self.blob_path(revision) else {
            return false;
        };
        if tokio::fs::metadata(&path).await.is_ok() {
            return true;
        }
        let Some(parent) = path.parent() else {
            return false;
        };
        if tokio::fs::create_dir_all(parent).await.is_err() {
            return false;
        }
        let tmp = parent.join(format!(
            ".{}.tmp",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("blob")
        ));
        if tokio::fs::write(&tmp, body).await.is_err() {
            return false;
        }
        if tokio::fs::rename(&tmp, &path).await.is_err() {
            let _ = tokio::fs::remove_file(&tmp).await;
            return false;
        }
        self.account_and_prune(body.len() as u64).await;
        true
    }

    pub async fn get_blob(&self, revision: &str) -> Option<Vec<u8>> {
        let path = self.blob_path(revision)?;
        tokio::fs::read(path).await.ok()
    }

    async fn blob_files(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        let mut out = Vec::new();
        let root = self.dir.join("objects");
        let Ok(mut shards) = tokio::fs::read_dir(&root).await else {
            return out;
        };
        while let Ok(Some(shard)) = shards.next_entry().await {
            let Ok(mut files) = tokio::fs::read_dir(shard.path()).await else {
                continue;
            };
            while let Ok(Some(file)) = files.next_entry().await {
                let Ok(meta) = file.metadata().await else {
                    continue;
                };
                if !meta.is_file() {
                    continue;
                }
                let modified = meta.modified().unwrap_or(UNIX_EPOCH);
                out.push((file.path(), meta.len(), modified));
            }
        }
        out
    }

    /// Track the store size without rescanning on every write; rescan once
    /// at first use, then drop the oldest blobs while over the cap.
    async fn account_and_prune(&self, added: u64) {
        let mut total = self.blob_bytes.lock().await;
        let current = match *total {
            Some(bytes) => bytes + added,
            None => self
                .blob_files()
                .await
                .iter()
                .map(|(_, size, _)| size)
                .sum(),
        };
        if current <= self.max_blob_bytes {
            *total = Some(current);
            return;
        }
        let mut files = self.blob_files().await;
        files.sort_by_key(|(_, _, modified)| *modified);
        let mut remaining: u64 = files.iter().map(|(_, size, _)| size).sum();
        let target = self.max_blob_bytes.saturating_mul(9) / 10;
        for (path, size, _) in files {
            if remaining <= target {
                break;
            }
            if tokio::fs::remove_file(&path).await.is_ok() {
                remaining = remaining.saturating_sub(size);
            }
        }
        *total = Some(remaining);
    }
}

/// A hooked call's hold on a path: which top-level session wrote it, and when.
#[derive(Debug, Clone)]
struct Claim {
    session_id: String,
    at: u64,
}

/// What a top-level session's hooked calls are up to, sub-agents included.
#[derive(Debug, Clone, Default)]
struct Activity {
    in_flight: usize,
    last_end: u64,
}

pub struct TurnLog {
    store: TurnStore,
    /// Reconciliation must not see a ref between its creation and record write.
    snapshot_gate: tokio::sync::RwLock<()>,
    /// Resume authority checks after a bounded batch of lookup failures.
    maintenance_cursor: Mutex<Option<PathBuf>>,
    pending: Mutex<HashMap<PendingKey, ReadImage>>,
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Sub-agent session → the (session, turn) that spawned it, learned
    /// from `turn-started` events and hook metadata. Every change a child
    /// makes is recorded under its top-level ancestor's turn.
    parents: std::sync::Mutex<HashMap<String, (String, String)>>,
    /// Path → the top-level session whose hooked call last touched it, so
    /// another session's workspace watch on the same root does not record
    /// that write as its own. A claim outlives its call by `CLAIM_TTL_MS`.
    claims: std::sync::Mutex<HashMap<String, Claim>>,
    /// Top-level session → its hooked calls in flight and when the last
    /// one ended; what a contested workspace watch consults before it
    /// records a write under the session.
    activity: std::sync::Mutex<HashMap<String, Activity>>,
    /// The `shell::turns::on-changed` feed, told of every stored record; unset
    /// in unit tests.
    changes: std::sync::OnceLock<Arc<crate::turn_events::TurnsChanged>>,
}

/// Where a child's changes belong: the top-level session and turn above it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootTurn {
    pub session_id: String,
    pub turn_id: String,
}

/// The harness stamps these into a child session's turn metadata, which
/// the hook envelope carries as `metadata`.
pub fn parent_of(metadata: Option<&Value>) -> Option<(String, String)> {
    let metadata = metadata?;
    let session = metadata.get("parent_session_id")?.as_str()?;
    let turn = metadata.get("parent_turn_id")?.as_str()?;
    Some((session.to_string(), turn.to_string()))
}

pub fn agent_name(metadata: Option<&Value>) -> Option<String> {
    metadata?
        .get("subagent_display")?
        .get("name")?
        .as_str()
        .map(str::to_string)
}

impl TurnLog {
    pub fn new(store: TurnStore) -> Self {
        Self {
            store,
            snapshot_gate: tokio::sync::RwLock::new(()),
            maintenance_cursor: Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
            locks: Mutex::new(HashMap::new()),
            parents: std::sync::Mutex::new(HashMap::new()),
            claims: std::sync::Mutex::new(HashMap::new()),
            activity: std::sync::Mutex::new(HashMap::new()),
            changes: std::sync::OnceLock::new(),
        }
    }

    /// Call `shell::turns::on-changed` whenever a record is stored.
    pub fn notify_changes(&self, feed: Arc<crate::turn_events::TurnsChanged>) {
        let _ = self.changes.set(feed);
    }

    fn parents(&self) -> std::sync::MutexGuard<'_, HashMap<String, (String, String)>> {
        self.parents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Remember who spawned a session. A parent link never changes once
    /// known; a stray later event cannot re-home a child.
    pub fn link_parent(&self, child_session: &str, parent_session: &str, parent_turn: &str) {
        if child_session == parent_session {
            return;
        }
        self.parents()
            .entry(child_session.to_string())
            .or_insert_with(|| (parent_session.to_string(), parent_turn.to_string()));
    }

    /// Follow parent links up to the top-level session. A session with no
    /// link is its own root; a cycle or an over-deep chain stops where it is.
    pub fn resolve_root(&self, session_id: &str, turn_id: &str) -> RootTurn {
        let parents = self.parents();
        let mut session = session_id.to_string();
        let mut turn = turn_id.to_string();
        for _ in 0..16 {
            match parents.get(&session) {
                Some((parent_session, parent_turn)) if parent_session != &session => {
                    session = parent_session.clone();
                    turn = parent_turn.clone();
                }
                _ => break,
            }
        }
        RootTurn {
            session_id: session,
            turn_id: turn,
        }
    }

    pub fn is_child(&self, session_id: &str) -> bool {
        self.parents().contains_key(session_id)
    }

    fn claims(&self) -> std::sync::MutexGuard<'_, HashMap<String, Claim>> {
        self.claims
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn activity(&self) -> std::sync::MutexGuard<'_, HashMap<String, Activity>> {
        self.activity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A hooked call of top-level `session_id` is writing `path`, or just
    /// did. Stale claims are dropped on the way.
    pub fn claim(&self, path: &str, session_id: &str) {
        self.claim_at(path, session_id, now_ms());
    }

    fn claim_at(&self, path: &str, session_id: &str, at: u64) {
        let mut claims = self.claims();
        claims.retain(|_, claim| at.saturating_sub(claim.at) <= CLAIM_TTL_MS);
        claims.insert(
            path.to_string(),
            Claim {
                session_id: session_id.to_string(),
                at,
            },
        );
    }

    /// Whether a hooked call of a top-level session other than `session_id`
    /// touched `path` within `CLAIM_TTL_MS`: that call's own record is the
    /// better one, and a watch of another session must not take the write.
    pub fn claimed_by_other(&self, path: &str, session_id: &str) -> bool {
        self.claimed_by_other_at(path, session_id, now_ms())
    }

    fn claimed_by_other_at(&self, path: &str, session_id: &str, at: u64) -> bool {
        self.claims().get(path).is_some_and(|claim| {
            claim.session_id != session_id && at.saturating_sub(claim.at) <= CLAIM_TTL_MS
        })
    }

    /// A hooked call of top-level `session_id`, or of one of its children,
    /// started.
    pub fn begin_call(&self, session_id: &str) {
        self.activity()
            .entry(session_id.to_string())
            .or_default()
            .in_flight += 1;
    }

    /// ... and ended.
    pub fn end_call(&self, session_id: &str) {
        self.end_call_at(session_id, now_ms());
    }

    fn end_call_at(&self, session_id: &str, at: u64) {
        let mut activity = self.activity();
        let entry = activity.entry(session_id.to_string()).or_default();
        entry.in_flight = entry.in_flight.saturating_sub(1);
        entry.last_end = entry.last_end.max(at);
    }

    /// Whether a hooked call of the top-level session, or of a child of it,
    /// is running or ended within `ACTIVITY_GRACE_MS` — the only time a
    /// write its workspace watch sees can be the session's own work.
    pub fn is_working(&self, session_id: &str) -> bool {
        self.is_working_at(session_id, now_ms())
    }

    fn is_working_at(&self, session_id: &str, at: u64) -> bool {
        self.activity().get(session_id).is_some_and(|activity| {
            activity.in_flight > 0 || at.saturating_sub(activity.last_end) <= ACTIVITY_GRACE_MS
        })
    }

    /// A `turn-started` event: a top-level turn opens its record and takes
    /// its title; a child turn only records its parent link — its work is
    /// recorded under the parent.
    pub async fn on_turn_opened(
        &self,
        session_id: &str,
        turn_id: &str,
        title: Option<&str>,
        parent: Option<(&str, &str)>,
    ) -> Result<(), Error> {
        if let Some((parent_session, parent_turn)) = parent {
            self.link_parent(session_id, parent_session, parent_turn);
            return Ok(());
        }
        if self.is_child(session_id) {
            return Ok(());
        }
        let at = now_ms();
        // The first characters of the prompt, as the timeline and the
        // launcher show them: a whole multi-paragraph prompt is never a title.
        let title = title
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| t.chars().take(TURN_TITLE_MAX_CHARS).collect::<String>());
        self.update(session_id, |record| {
            let turn = turn_mut(record, turn_id, at);
            if turn.title.is_none() {
                turn.title = title;
            }
        })
        .await
    }

    /// A `turn-completed` event for a child closes nothing: the parent's own
    /// completion closes the turn the child's work was recorded under.
    pub async fn on_turn_closed(&self, session_id: &str, turn_id: &str) -> Result<(), Error> {
        if self.is_child(session_id) {
            return Ok(());
        }
        self.on_turn_completed(session_id, turn_id).await
    }

    async fn session_lock(&self, session_id: &str) -> Arc<Mutex<()>> {
        let mut locks = self.locks.lock().await;
        locks
            .entry(session_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    pub async fn load(&self, session_id: &str) -> Result<SessionRecord, Error> {
        self.store.load(session_id).await
    }

    /// A turn with the bodies of its files filled in, within the response
    /// budget: from the root's tree snapshots when the turn has them, else
    /// from the hooks' pre-image blobs, with each file's `after` taken from
    /// the first later turn that kept the same path as its own pre-image.
    pub async fn inflate(&self, record: &SessionRecord, mut turn: TurnRecord) -> TurnRecord {
        let mut budget = MAX_RESPONSE_BODY_BYTES;
        let later: Vec<&TurnRecord> = record
            .turns
            .iter()
            .skip_while(|candidate| candidate.turn_id != turn.turn_id)
            .skip(1)
            .collect();
        for file in &mut turn.files {
            if file.after.is_none() {
                file.after = later
                    .iter()
                    .find_map(|candidate| candidate.files.iter().find(|f| f.path == file.path))
                    .and_then(|next| next.before.clone());
            }
        }
        self.inflate_from_trees(&later, &mut turn, &mut budget)
            .await;
        for file in &mut turn.files {
            if let Some(before) = &mut file.before {
                self.inflate_image(before, &mut budget).await;
            }
            if let Some(after) = &mut file.after {
                self.inflate_image(after, &mut budget).await;
            }
        }
        turn
    }

    /// The sides of every file under the snapshot root, from the trees.
    /// The after tree is the turn's own, else the next later turn's before
    /// on the same root; with neither, the working copy stands. A tree
    /// describes the root at the instant it was taken: a file the turn
    /// was still gaining after that (a sub-agent at work past its
    /// parent's end) is not in it, and a file the record says exists but
    /// the tree lacks is outside what a photo sees, so those two keep the
    /// working copy as their after side.
    async fn inflate_from_trees(
        &self,
        later: &[&TurnRecord],
        turn: &mut TurnRecord,
        budget: &mut usize,
    ) {
        let Some(snapshot) = turn.snapshot.clone() else {
            return;
        };
        let (after, after_at) = match &snapshot.after {
            Some(tree) => (Some(tree.clone()), snapshot.after_at),
            None => later
                .iter()
                .find_map(|next| {
                    let candidate = next.snapshot.as_ref()?;
                    if candidate.root != snapshot.root {
                        return None;
                    }
                    let tree = candidate.before.clone()?;
                    Some((
                        Some(tree),
                        Some(candidate.before_at.unwrap_or(next.started_at)),
                    ))
                })
                .unwrap_or((None, None)),
        };
        let Some(repo) = SnapshotRepo::open(
            &self.repos_dir(),
            Path::new(&snapshot.root),
            &self.store.dir,
        )
        .await
        else {
            return;
        };
        let rels: Vec<(usize, String)> = turn
            .files
            .iter()
            .enumerate()
            .filter_map(|(index, file)| {
                rel_under(&snapshot.root, &file.path).map(|rel| (index, rel))
            })
            .collect();
        let paths: Vec<String> = rels.iter().map(|(_, rel)| rel.clone()).collect();
        for (tree, side) in [
            (snapshot.before.as_deref(), Side::Before),
            (after.as_deref(), Side::After),
        ] {
            let Some(tree) = tree else {
                continue;
            };
            let bodies = repo
                .bodies(
                    tree,
                    &paths,
                    MAX_RESPONSE_BODY_BYTES as u64,
                    self.store.snapshot_max_file_bytes,
                )
                .await;
            for (index, rel) in &rels {
                // A path the snapshots leave out keeps what the hooks saw.
                let Some(body) = bodies.get(rel).filter(|b| !matches!(b, Body::Excluded)) else {
                    continue;
                };
                let file = &mut turn.files[*index];
                if side == Side::After {
                    let stale = after_at.is_some_and(|at| file.last_seen > at);
                    let contradicts = matches!(body, Body::Missing) && file.kind != "deleted";
                    if stale || contradicts {
                        continue;
                    }
                }
                let image = image_from_body(body, budget);
                match side {
                    Side::Before => {
                        // The tree knows whether the path existed; the
                        // watcher only guessed from the events it saw.
                        if image.missing && file.kind == "modified" {
                            file.kind = "created".to_string();
                        } else if !image.missing && file.kind == "created" {
                            file.kind = "modified".to_string();
                        }
                        file.before = Some(image);
                    }
                    Side::After => file.after = Some(image),
                }
            }
        }
    }

    async fn inflate_image(&self, image: &mut PreImage, budget: &mut usize) {
        if !image.stored || image.content.is_some() {
            return;
        }
        let Some(revision) = image.revision.as_deref() else {
            return;
        };
        match self.store.get_blob(revision).await {
            Some(bytes) if bytes.len() <= *budget => match String::from_utf8(bytes) {
                Ok(text) => {
                    *budget -= text.len();
                    image.content = Some(text);
                }
                Err(_) => image.binary = true,
            },
            Some(_) => image.truncated = true,
            None => image.stored = false,
        }
    }

    async fn update<F>(&self, session_id: &str, apply: F) -> Result<(), Error>
    where
        F: FnOnce(&mut SessionRecord),
    {
        let _snapshot_guard = self.snapshot_gate.read().await;
        let lock = self.session_lock(session_id).await;
        let _guard = lock.lock().await;
        self.update_locked(session_id, apply).await
    }

    /// `update` for a caller already holding the session lock.
    async fn update_locked<F>(&self, session_id: &str, apply: F) -> Result<(), Error>
    where
        F: FnOnce(&mut SessionRecord),
    {
        let mut record = self.store.load(session_id).await?;
        apply(&mut record);
        enforce_budgets(&mut record);
        self.store.store(&record).await?;
        if let Some(feed) = self.changes.get() {
            feed.notify(session_id);
        }
        // Maintenance releases obsolete refs from these durable records.
        // Git cleanup must not extend the session lock or delay a turn hook.
        Ok(())
    }

    fn repos_dir(&self) -> PathBuf {
        self.store.dir.join("repos")
    }

    /// `pre_turn`: photograph the root before a turn's first call. A
    /// child's turn maps to the top-level turn its work is recorded under;
    /// a before taken once that turn has written would misdate those
    /// writes, so only a turn with nothing recorded yet takes one.
    pub async fn on_pre_turn(&self, input: HookInput) {
        let (Some(session_id), Some(turn_id)) = (input.session_id, input.turn_id) else {
            return;
        };
        if let Some((parent_session, parent_turn)) = parent_of(input.metadata.as_ref()) {
            self.link_parent(&session_id, &parent_session, &parent_turn);
        }
        let Some(root) = session_root(input.metadata.as_ref()) else {
            return;
        };
        let target = self.resolve_root(&session_id, &turn_id);
        self.snapshot_turn(&target, &root, Side::Before).await;
    }

    /// `post_turn`: photograph the root as the turn leaves it. A child's
    /// completion retakes its parent's after: the parent may have ended
    /// first, with the child still writing.
    pub async fn on_post_turn(&self, input: HookInput) {
        let (Some(session_id), Some(turn_id)) = (input.session_id, input.turn_id) else {
            return;
        };
        if let Some((parent_session, parent_turn)) = parent_of(input.metadata.as_ref()) {
            self.link_parent(&session_id, &parent_session, &parent_turn);
        }
        let Some(root) = session_root(input.metadata.as_ref()) else {
            return;
        };
        let target = self.resolve_root(&session_id, &turn_id);
        self.snapshot_turn(&target, &root, Side::After).await;
    }

    async fn snapshot_turn(&self, target: &RootTurn, root: &str, side: Side) {
        let _snapshot_guard = self.snapshot_gate.read().await;
        let lock = self.session_lock(&target.session_id).await;
        let _guard = lock.lock().await;
        if side == Side::Before {
            let Ok(record) = self.store.load(&target.session_id).await else {
                return;
            };
            let taken = record
                .turns
                .iter()
                .find(|turn| turn.turn_id == target.turn_id)
                .is_some_and(|turn| {
                    !turn.files.is_empty()
                        || turn
                            .snapshot
                            .as_ref()
                            .is_some_and(|snapshot| snapshot.before.is_some())
                });
            if taken {
                return;
            }
        }
        let Some(repo) =
            SnapshotRepo::open(&self.repos_dir(), Path::new(root), &self.store.dir).await
        else {
            return;
        };
        let stem = session_file_stem(&target.session_id);
        let taken_at = now_ms();
        let tree = match repo
            .snapshot(
                &stem,
                self.store.snapshot_max_file_bytes,
                self.store.snapshot_min_free_bytes,
            )
            .await
        {
            Ok(tree) => tree,
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    session_id = %target.session_id,
                    side = side.as_str(),
                    "turn snapshot: not taken"
                );
                return;
            }
        };
        repo.keep_ref(&ref_name(&stem, &target.turn_id, side), &tree)
            .await;
        let canonical_root = repo.root().to_string_lossy().into_owned();
        let at = now_ms();
        let result = self
            .update_locked(&target.session_id, |record| {
                let turn = turn_mut(record, &target.turn_id, at);
                let snapshot = turn.snapshot.get_or_insert_with(|| TurnSnapshot {
                    root: canonical_root.clone(),
                    before: None,
                    before_at: None,
                    after: None,
                    after_at: None,
                });
                if snapshot.root != canonical_root {
                    // The session moved roots mid-turn: trees of another
                    // root say nothing about this one.
                    *snapshot = TurnSnapshot {
                        root: canonical_root,
                        before: None,
                        before_at: None,
                        after: None,
                        after_at: None,
                    };
                }
                match side {
                    Side::Before => {
                        snapshot.before = Some(tree);
                        snapshot.before_at = Some(taken_at);
                    }
                    Side::After => {
                        snapshot.after = Some(tree);
                        snapshot.after_at = Some(taken_at);
                    }
                }
            })
            .await;
        if let Err(e) = result {
            tracing::warn!(error = %e, "turn snapshot: not recorded");
        }
        if side == Side::After {
            tokio::spawn(async move { repo.gc_auto().await });
        }
    }

    /// Open a top-level turn without a title (tests and older callers).
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn on_turn_started(&self, session_id: &str, turn_id: &str) -> Result<(), Error> {
        let at = now_ms();
        self.update(session_id, |record| {
            turn_mut(record, turn_id, at);
        })
        .await
    }

    /// Record a batch of watch-observed changes under a turn. A path a
    /// hooked call of another top-level session just touched is left out:
    /// that call recorded it, pre-image and all, and a watch that shares
    /// the root with it only saw the write.
    pub async fn fold_observed(
        &self,
        session_id: &str,
        turn_id: &str,
        root: &str,
        changes: Vec<(String, &'static str)>,
    ) {
        let at = now_ms();
        let target = self.resolve_root(session_id, turn_id);
        let changes: Vec<(String, &'static str)> = changes
            .into_iter()
            .filter(|(path, _)| !self.claimed_by_other(path, &target.session_id))
            .collect();
        if changes.is_empty() {
            return;
        }
        let agent = (target.session_id != session_id).then(|| AgentRef {
            session_id: session_id.to_string(),
            name: None,
        });
        let result = self
            .update(&target.session_id, |record| {
                let turn = turn_mut(record, &target.turn_id, at);
                for (path, kind) in changes {
                    record_observed(turn, path, root, kind, at, agent.clone());
                }
            })
            .await;
        if let Err(e) = result {
            tracing::warn!(error = %e, session_id, "turn observe: fold not recorded");
        }
    }

    pub async fn on_turn_completed(&self, session_id: &str, turn_id: &str) -> Result<(), Error> {
        let at = now_ms();
        // No call of a finished turn is still running; a post hook that
        // never arrived must not leave the session "working" for good.
        {
            let mut activity = self.activity();
            let entry = activity.entry(session_id.to_string()).or_default();
            entry.in_flight = 0;
            entry.last_end = entry.last_end.max(at);
        }
        self.update(session_id, |record| {
            // A stopped turn that is still observing completes twice; it ended at the first.
            turn_mut(record, turn_id, at).ended_at.get_or_insert(at);
        })
        .await
    }

    pub async fn adopt_root(
        &self,
        session_id: &str,
        turn_id: &str,
        root: &str,
    ) -> Result<usize, Error> {
        let root = tokio::fs::canonicalize(root)
            .await
            .map_err(|error| Error::Handler(format!("project root is not accessible: {error}")))?;
        if !root.is_dir() {
            return Err(Error::Handler("project root is not a directory".into()));
        }
        let record = self.load(session_id).await?;
        let started_at = record
            .turns
            .iter()
            .find(|turn| turn.turn_id == turn_id)
            .map(|turn| turn.started_at)
            .ok_or_else(|| Error::Handler("turn is not present in session history".into()))?;
        let scan_root = root.clone();
        let files =
            tokio::task::spawn_blocking(move || scan_adopted_project(&scan_root, started_at))
                .await
                .map_err(|error| Error::Handler(format!("project scan failed: {error}")))?;
        let count = files.len();
        let root = root.to_string_lossy().into_owned();
        let at = now_ms();
        self.update(session_id, |record| {
            let turn = turn_mut(record, turn_id, at);
            for (path, after_revision) in files {
                // Only while the whole record has room: a revert removes these,
                // and in a full one the originals of a copy may be missing.
                if turn.files.len() >= MAX_FILES_PER_TURN
                    && turn.files.iter().all(|f| f.path != path)
                {
                    continue;
                }
                record_file(
                    turn,
                    FileRecord {
                        path,
                        root: Some(root.clone()),
                        kind: "created".into(),
                        cause: "ade::working-directory::propose".into(),
                        first_seen: at,
                        last_seen: at,
                        from: None,
                        before: Some(PreImage {
                            revision: None,
                            content: None,
                            truncated: false,
                            stored: false,
                            missing: true,
                            binary: false,
                        }),
                        after_revision: Some(after_revision),
                        agent: None,
                        after: None,
                    },
                );
            }
        })
        .await?;
        Ok(count)
    }

    pub async fn on_pre_call(&self, input: HookInput) {
        let (Some(session_id), Some(turn_id), Some(call)) =
            (input.session_id, input.turn_id, input.call)
        else {
            return;
        };
        if let Some((parent_session, parent_turn)) = parent_of(input.metadata.as_ref()) {
            self.link_parent(&session_id, &parent_session, &parent_turn);
        }
        // Every hooked call counts, paths or not: a `shell::exec` is what a
        // contested workspace watch attributes its writes by.
        let target = self.resolve_root(&session_id, &turn_id);
        self.begin_call(&target.session_id);
        let touches = touches(&call, None);
        if touches.is_empty() {
            return;
        }
        let root = session_root(input.metadata.as_ref());
        let mut pending = self.pending.lock().await;
        for touch in touches {
            let path = absolute_path(&touch.path, root.as_deref());
            self.claim(&path, &target.session_id);
            let read = read_pre_image(&path).await;
            pending.insert(
                PendingKey {
                    session_id: target.session_id.clone(),
                    turn_id: target.turn_id.clone(),
                    path,
                },
                read,
            );
        }
    }

    pub async fn on_post_call(&self, input: HookInput) {
        let (Some(session_id), Some(turn_id), Some(call)) =
            (input.session_id, input.turn_id, input.call)
        else {
            return;
        };
        if let Some((parent_session, parent_turn)) = parent_of(input.metadata.as_ref()) {
            self.link_parent(&session_id, &parent_session, &parent_turn);
        }
        let target = self.resolve_root(&session_id, &turn_id);
        self.end_call(&target.session_id);
        let touches = touches(&call, input.result.as_ref().map(|r| &r.details));
        if touches.is_empty() {
            return;
        }
        let failed = input.result.as_ref().is_some_and(|r| r.is_error);
        let root = session_root(input.metadata.as_ref());
        let agent = (target.session_id != session_id).then(|| AgentRef {
            session_id: session_id.clone(),
            name: agent_name(input.metadata.as_ref()),
        });
        let at = now_ms();
        let mut changes: Vec<FileRecord> = Vec::new();
        for touch in touches {
            let path = absolute_path(&touch.path, root.as_deref());
            // The write is done and another session's watch has yet to see
            // it: the claim runs from here.
            self.claim(&path, &target.session_id);
            let key = PendingKey {
                session_id: target.session_id.clone(),
                turn_id: target.turn_id.clone(),
                path: path.clone(),
            };
            let pending = self.pending.lock().await.remove(&key);
            if failed {
                continue;
            }
            let before = match pending {
                Some(ReadImage {
                    mut image,
                    body: Some(body),
                }) => {
                    if let Some(revision) = image.revision.as_deref() {
                        image.stored = self.store.put_blob(revision, &body).await;
                    }
                    Some(image)
                }
                Some(ReadImage { image, body: None }) => Some(image),
                None => None,
            };
            let after_revision = if touch.kind == "deleted" {
                None
            } else {
                read_revision(&path).await
            };
            changes.push(FileRecord {
                path,
                root: root.clone(),
                kind: touch.kind.to_string(),
                cause: call.function_id.clone(),
                first_seen: at,
                last_seen: at,
                from: touch.from.map(|from| absolute_path(&from, root.as_deref())),
                before,
                after_revision,
                agent: agent.clone(),
                after: None,
            });
        }
        if changes.is_empty() {
            return;
        }
        if let Err(e) = self
            .update(&target.session_id, |record| {
                let turn = turn_mut(record, &target.turn_id, at);
                for change in changes {
                    record_file(turn, change);
                }
            })
            .await
        {
            tracing::warn!(error = %e, "turn log: recording a change failed");
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListInput {
    pub session_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TurnSummary {
    pub turn_id: String,
    pub started_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    /// First characters of the message that started the turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub file_count: usize,
    /// Paths with their change kind, without bodies.
    pub files: Vec<FileHead>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FileHead {
    pub path: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// The sub-agent that made the change, when it was not the turn's own
    /// session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentRef>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    pub session_id: String,
    /// Newest first.
    pub turns: Vec<TurnSummary>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetInput {
    pub session_id: String,
    /// Omit for the newest turn.
    #[serde(default)]
    pub turn_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct GetOutput {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnRecord>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AdoptRootInput {
    pub session_id: String,
    pub turn_id: String,
    pub root: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AdoptRootOutput {
    pub recorded: usize,
}

pub fn register(
    iii: &IIIClient,
    config: &TurnsConfig,
    resolver: crate::code::state::ResolverCell,
    runtime: Arc<tokio::sync::RwLock<crate::configuration::ShellRuntime>>,
) -> Arc<TurnLog> {
    let data_dir = config.resolved_data_dir();
    let log = Arc::new(TurnLog::new(
        TurnStore::new(data_dir.clone(), config.max_blob_bytes)
            .with_snapshot_max_file_bytes(config.snapshot_max_file_bytes),
    ));
    // Surfaces that list a session's turns hear each stored record instead
    // of asking again on a timer.
    log.notify_changes(crate::turn_events::register_turns_changed(iii));
    maintenance::register(iii, log.clone());
    let observers = crate::turn_observe::TurnObservers::new(log.clone(), data_dir);
    let follow = Arc::new(crate::worktree_follow::WorktreeFollow::default());

    {
        let log = log.clone();
        let observers = observers.clone();
        let follow = follow.clone();
        iii.register_function(
            PRE_HOOK_FN_ID,
            RegisterFunction::new_async(move |input: HookInput| {
                let log = log.clone();
                let observers = observers.clone();
                let follow = follow.clone();
                async move {
                    // First, as `observers.ensure` can outlive the hook
                    // timeout. A holder sorted after this hook leaves the
                    // snapshot from before its hold: only a worktree the
                    // command names can still be adopted.
                    follow.on_pre(&input).await;
                    if let (Some(session_id), Some(turn_id)) =
                        (input.session_id.as_deref(), input.turn_id.as_deref())
                    {
                        let root = session_root(input.metadata.as_ref());
                        observers.ensure(session_id, turn_id, root.as_deref()).await;
                    }
                    log.on_pre_call(input).await;
                    Ok::<HookOutput, Error>(HookOutput::default())
                }
            })
            .description(
                "Internal: keeps the pre-image of a file a shell or coder call is about to \
                 change, and the git worktree list before a `worktree` exec. Observes only; \
                 always continues.",
            )
            .metadata(json!({ "internal": true, "trace_hidden": true })),
        );
    }
    {
        let log = log.clone();
        iii.register_function(
            POST_HOOK_FN_ID,
            RegisterFunction::new_async(move |input: HookInput| {
                let log = log.clone();
                let follow = follow.clone();
                let runtime = runtime.clone();
                async move {
                    let cfg = runtime.read().await.config.clone();
                    let root = follow.on_post(&input, cfg).await;
                    log.on_post_call(input).await;
                    Ok::<HookOutput, Error>(HookOutput::moved_to(root))
                }
            })
            .description(
                "Internal: records a file change made through a shell or coder call into \
                 the session's durable change history, and moves the session into a git \
                 worktree its exec created (`mutations.fs_scope.root`). Always continues.",
            )
            .metadata(json!({ "internal": true, "trace_hidden": true })),
        );
    }
    {
        let log = log.clone();
        iii.register_function(
            ADOPT_ROOT_FN_ID,
            RegisterFunction::new_async(move |input: AdoptRootInput| {
                let log = log.clone();
                async move {
                    let recorded = log
                        .adopt_root(&input.session_id, &input.turn_id, &input.root)
                        .await?;
                    Ok::<AdoptRootOutput, Error>(AdoptRootOutput { recorded })
                }
            })
            .description(
                "Internal: add a newly created project root to the active Harness turn after a confirmed workspace proposal.",
            )
            .metadata(json!({ "internal": true, "trace_hidden": true })),
        );
    }
    {
        let log = log.clone();
        iii.register_function(
            PRE_TURN_FN_ID,
            RegisterFunction::new_async(move |input: HookInput| {
                let log = log.clone();
                async move {
                    log.on_pre_turn(input).await;
                    Ok::<HookOutput, Error>(HookOutput::default())
                }
            })
            .description(
                "Internal: photographs the session's workspace root before a turn's first call, \
                 so every file the turn changes has an exact before, however it is written. \
                 Observes only; always continues.",
            )
            .metadata(json!({ "internal": true, "trace_hidden": true })),
        );
    }
    {
        let log = log.clone();
        iii.register_function(
            POST_TURN_FN_ID,
            RegisterFunction::new_async(move |input: HookInput| {
                let log = log.clone();
                async move {
                    log.on_post_turn(input).await;
                    Ok::<HookOutput, Error>(HookOutput::default())
                }
            })
            .description(
                "Internal: photographs the session's workspace root as a turn ends, the after \
                 side of every file it changed. Observes only; always continues.",
            )
            .metadata(json!({ "internal": true, "trace_hidden": true })),
        );
    }
    // The harness hook observers stay pending until the harness registers
    // its hook functions; each lives as long as this worker's connection.
    for (point, function_id) in [
        ("harness::hook::on-pre-turn", PRE_TURN_FN_ID),
        ("harness::hook::on-post-turn", POST_TURN_FN_ID),
    ] {
        iii.observe(
            Source::function(point)
                .args(json!({ "timeout_ms": SNAPSHOT_TIMEOUT_MS, "on_error": "fail_open" })),
            function_id,
        );
    }
    for (point, function_id) in [
        ("harness::hook::on-pre-call", PRE_HOOK_FN_ID),
        ("harness::hook::on-post-call", POST_HOOK_FN_ID),
    ] {
        iii.observe(
            Source::function(point).args(json!({
                "functions": HOOK_FUNCTIONS,
                "timeout_ms": HOOK_TIMEOUT_MS,
                "on_error": "fail_open",
            })),
            function_id,
        );
    }

    {
        let log = log.clone();
        iii.register_function(
            STARTED_FN_ID,
            RegisterFunction::new_async(move |delivered: Delivered<TurnEvent>| {
                let log = log.clone();
                async move {
                    let event = delivered_event(delivered).unwrap_or_default();
                    if let (Some(session_id), Some(turn_id)) = (event.session_id, event.turn_id) {
                        let parent = event
                            .parent
                            .as_ref()
                            .and_then(|p| Some((p.session_id.as_deref()?, p.turn_id.as_deref()?)));
                        if let Err(e) = log
                            .on_turn_opened(
                                &session_id,
                                &turn_id,
                                event.message_preview.as_deref(),
                                parent,
                            )
                            .await
                        {
                            tracing::warn!(error = %e, "turn log: turn start not recorded");
                        }
                    }
                    Ok::<Ack, Error>(Ack { ok: true })
                }
            })
            .description("Internal: opens a turn in the session's change history.")
            .metadata(json!({ "internal": true, "trace_hidden": true })),
        );
    }
    {
        let log = log.clone();
        let observers = observers.clone();
        iii.register_function(
            COMPLETED_FN_ID,
            RegisterFunction::new_async(move |delivered: Delivered<TurnEvent>| {
                let log = log.clone();
                let observers = observers.clone();
                async move {
                    let event = delivered_event(delivered).unwrap_or_default();
                    if let (Some(session_id), Some(turn_id)) = (event.session_id, event.turn_id) {
                        if let Err(e) = log.on_turn_closed(&session_id, &turn_id).await {
                            tracing::warn!(error = %e, "turn log: turn end not recorded");
                        }
                        observers.complete(&session_id, &turn_id);
                    }
                    Ok::<Ack, Error>(Ack { ok: true })
                }
            })
            .description("Internal: closes a turn in the session's change history.")
            .metadata(json!({ "internal": true, "trace_hidden": true })),
        );
    }
    for (event, function_id) in [
        ("harness::on-turn-started", STARTED_FN_ID),
        ("harness::on-turn-completed", COMPLETED_FN_ID),
    ] {
        iii.observe(
            Source::function(event).capture([Capture::Output]),
            function_id,
        );
    }

    {
        let log = log.clone();
        iii.register_function(
            "shell::turns::list",
            RegisterFunction::new_async(move |input: ListInput| {
                let log = log.clone();
                async move {
                    let record = log.load(&input.session_id).await?;
                    let turns = record
                        .turns
                        .iter()
                        .rev()
                        .map(|turn| TurnSummary {
                            turn_id: turn.turn_id.clone(),
                            started_at: turn.started_at,
                            ended_at: turn.ended_at,
                            title: turn.title.clone(),
                            file_count: turn.files.len(),
                            files: turn
                                .files
                                .iter()
                                .map(|f| FileHead {
                                    path: f.path.clone(),
                                    kind: f.kind.clone(),
                                    root: f.root.clone(),
                                    agent: f.agent.clone(),
                                })
                                .collect(),
                        })
                        .collect();
                    Ok::<ListOutput, Error>(ListOutput {
                        session_id: record.session_id,
                        turns,
                    })
                }
            })
            .description(
                "List the turns of a harness session with the files each one changed through \
                 shell or coder functions, newest first. Paths and kinds only; use \
                 shell::turns::get for the pre-images.",
            ),
        );
    }
    {
        let log = log.clone();
        iii.register_function(
            "shell::turns::get",
            RegisterFunction::new_async(move |input: GetInput| {
                let log = log.clone();
                async move {
                    let record = log.load(&input.session_id).await?;
                    let turn = match &input.turn_id {
                        Some(turn_id) => record.turns.iter().find(|t| &t.turn_id == turn_id),
                        None => record.turns.last(),
                    }
                    .cloned();
                    let turn = match turn {
                        Some(turn) => Some(log.inflate(&record, turn).await),
                        None => None,
                    };
                    Ok::<GetOutput, Error>(GetOutput {
                        session_id: input.session_id,
                        turn,
                    })
                }
            })
            .description(
                "Fetch one turn of a session's change history: every file it changed, the \
                 change kind, the function that made it, the sub-agent that did it when one \
                 did, the file's body before the turn and, once the turn has ended or a later \
                 turn kept it, the body it left behind (`after`). Bodies come from the root's \
                 tree snapshots when the turn has them, hooked or not, else from the hooks' \
                 pre-images; 1 MiB of bodies per response. Omit turn_id for the newest turn.",
            ),
        );
    }
    {
        let log = log.clone();
        let resolver = resolver.clone();
        iii.register_function(
            "shell::turns::revert",
            RegisterFunction::new_async(move |input: RevertInput| {
                let log = log.clone();
                let resolver = resolver.clone();
                async move {
                    let resolver = resolver.read().await.clone();
                    let allow = |path: &str| {
                        resolver
                            .deny_only(path)
                            .map(|_| ())
                            .map_err(crate::code::error::err_to_string)
                    };
                    log.revert(
                        &input.session_id,
                        &input.turn_id,
                        input.paths.as_deref(),
                        &allow,
                        resolver.own_files(input.fs_scope.as_ref()).as_ref(),
                    )
                    .await
                }
            })
            .description(
                "Undo the file changes one turn made, from the pre-images kept in the change \
                 history: created files are removed, modified and deleted files get their \
                 earlier body back, moved files return to their original path. Pass `paths` to \
                 revert a subset. Per-file results say what happened; bodies that were never \
                 stored are reported, not guessed.",
            ),
        );
    }
    tracing::info!(
        "registered shell::turns::list, shell::turns::get, shell::turns::revert, shell::turns::adopt-root and the turn-history hooks"
    );
    log
}

// ── shell::turns::revert ──────────────────────────────────────────────
//
// Roll a turn back file by file from the pre-images the hooks kept. A
// created file is removed, a modified or deleted one gets its stored
// body back, a moved one goes back where it came from. Files whose body
// was never stored (over the cap, binary, unreadable at the time) are
// reported, never guessed at; the caller decides what to do with them.

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RevertInput {
    pub session_id: String,
    pub turn_id: String,
    /// Restrict the revert to these absolute paths; omit for every file
    /// the turn changed.
    #[serde(default)]
    pub paths: Option<Vec<String>>,
    /// Internal harness filesystem scope; omitted from published schema.
    #[serde(default)]
    #[schemars(skip)]
    pub fs_scope: Option<crate::fs::FsScope>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct RevertFileResult {
    pub path: String,
    /// The recorded change kind that was undone.
    pub kind: String,
    /// `restored` (body written back), `removed`, `moved-back`, or
    /// `skipped` (nothing to undo, e.g. a delete of a file that never
    /// existed).
    pub action: String,
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RevertOutput {
    pub session_id: String,
    pub turn_id: String,
    pub results: Vec<RevertFileResult>,
    /// Files whose revert succeeded (skips included).
    pub reverted: usize,
    /// Files whose revert failed; their `error` says why.
    pub failed: usize,
}

/// How a recorded change is undone, decided from the record alone so the
/// plan is testable without touching a filesystem.
#[derive(Debug, PartialEq, Eq)]
pub enum RevertStep {
    /// Delete the path (a file the turn created).
    Remove,
    /// Write the stored body under `revision` back to the path.
    Restore { revision: String },
    /// Rename the path back to `from`, then restore an overwritten body
    /// at the path when one was stored.
    MoveBack {
        from: String,
        overwritten: Option<String>,
    },
    /// Nothing to do: the turn deleted a path that did not exist.
    Skip,
    /// Cannot be undone: the pre-image body is not in the store.
    Unavailable(&'static str),
}

pub fn revert_step(file: &FileRecord) -> RevertStep {
    let stored_revision = file
        .before
        .as_ref()
        .filter(|before| before.stored)
        .and_then(|before| before.revision.clone());
    let missing_before = file.before.as_ref().is_some_and(|before| before.missing);
    if let Some(from) = &file.from {
        return RevertStep::MoveBack {
            from: from.clone(),
            overwritten: stored_revision,
        };
    }
    // A body kept from before the turn is the undo, whatever the watcher
    // called the change: FSEvents reports a truncating write to an
    // existing file as a creation, and removing it would lose the file.
    if let Some(revision) = stored_revision {
        return RevertStep::Restore { revision };
    }
    match file.kind.as_str() {
        "deleted" if missing_before => RevertStep::Skip,
        // A pre-image that says the file was there, with no body kept: the
        // watcher's "created" was a truncating write (FSEvents), and
        // removing the file would lose it.
        "created" if file.before.as_ref().is_some_and(|before| !before.missing) => {
            RevertStep::Unavailable(
                "the file existed before the turn, but its body was not kept \
                 (too large, or left out of the turn snapshots)",
            )
        }
        // The path did not exist before the turn, whatever the watcher
        // called the change.
        "created" => RevertStep::Remove,
        _ if missing_before => RevertStep::Remove,
        _ if file.before.is_none() => RevertStep::Unavailable(
            "no pre-image was recorded for this change (observed through the watcher)",
        ),
        _ => RevertStep::Unavailable(
            "the pre-image body is not in the store (too large, binary, or pruned)",
        ),
    }
}

impl TurnLog {
    /// Undo the recorded changes of one turn. `allow` is the deny gate
    /// every touched path must pass (operator denylist, non-accessible
    /// globs); the paths themselves come from this worker's own records.
    /// `own`: what an agent's revert leaves as it is.
    pub async fn revert(
        &self,
        session_id: &str,
        turn_id: &str,
        only: Option<&[String]>,
        allow: &(dyn Fn(&str) -> Result<(), String> + Sync),
        own: Option<&OwnFiles>,
    ) -> Result<RevertOutput, Error> {
        let record = self.load(session_id).await?;
        let turn = record
            .turns
            .into_iter()
            .find(|turn| turn.turn_id == turn_id)
            .ok_or_else(|| Error::Handler("turn is not present in session history".into()))?;
        let turn = self.seed_before_from_tree(turn).await;
        let wanted: Option<std::collections::HashSet<&str>> =
            only.map(|paths| paths.iter().map(String::as_str).collect());
        // Later changes are undone first so a file moved and then edited
        // in the same turn lands back in its original place with its
        // original body.
        let mut files = turn.files;
        files.sort_by_key(|file| std::cmp::Reverse(file.last_seen));
        let mut results = Vec::new();
        for file in files {
            if wanted
                .as_ref()
                .is_some_and(|set| !set.contains(file.path.as_str()))
            {
                continue;
            }
            let step = revert_step(&file);
            let outcome = self.apply_revert(&file, &step, allow, own).await;
            let action = match &step {
                RevertStep::Remove => "removed",
                RevertStep::Restore { .. } => "restored",
                RevertStep::MoveBack { .. } => "moved-back",
                RevertStep::Skip => "skipped",
                RevertStep::Unavailable(_) => "unavailable",
            };
            results.push(RevertFileResult {
                path: file.path,
                kind: file.kind,
                action: action.to_string(),
                success: outcome.is_ok(),
                error: outcome.err(),
            });
        }
        let reverted = results.iter().filter(|r| r.success).count();
        let failed = results.len() - reverted;
        Ok(RevertOutput {
            session_id: session_id.to_string(),
            turn_id: turn_id.to_string(),
            results,
            reverted,
            failed,
        })
    }

    async fn apply_revert(
        &self,
        file: &FileRecord,
        step: &RevertStep,
        allow: &(dyn Fn(&str) -> Result<(), String> + Sync),
        own: Option<&OwnFiles>,
    ) -> Result<(), String> {
        allow(&file.path)?;
        if let Some(own) = own {
            self.check_own(own, file, step).await?;
        }
        match step {
            RevertStep::Skip => Ok(()),
            RevertStep::Unavailable(reason) => Err((*reason).to_string()),
            RevertStep::Remove => match tokio::fs::metadata(&file.path).await {
                Ok(md) if md.is_dir() => tokio::fs::remove_dir(&file.path)
                    .await
                    .map_err(|e| format!("remove directory failed: {e}")),
                Ok(_) => tokio::fs::remove_file(&file.path)
                    .await
                    .map_err(|e| format!("remove failed: {e}")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("stat failed: {e}")),
            },
            RevertStep::Restore { revision } => self.write_blob(&file.path, revision).await,
            RevertStep::MoveBack { from, overwritten } => {
                allow(from)?;
                if tokio::fs::metadata(from).await.is_ok() {
                    return Err(format!("cannot move back: {from} exists"));
                }
                if tokio::fs::metadata(&file.path).await.is_err() {
                    return Err("cannot move back: the moved file is gone".into());
                }
                if let Some(parent) = Path::new(from).parent() {
                    tokio::fs::create_dir_all(parent)
                        .await
                        .map_err(|e| format!("create parent failed: {e}"))?;
                }
                tokio::fs::rename(&file.path, from)
                    .await
                    .map_err(|e| format!("move back failed: {e}"))?;
                match overwritten {
                    Some(revision) => self.write_blob(&file.path, revision).await,
                    None => Ok(()),
                }
            }
        }
    }

    /// An agent's revert leaves [`OwnFiles`] alone: by the paths it changes and
    /// by what would lie there afterwards. Asked before the step's first change.
    async fn check_own(
        &self,
        own: &OwnFiles,
        file: &FileRecord,
        step: &RevertStep,
    ) -> Result<(), String> {
        let path = Path::new(&file.path);
        if own.holds(path, true) {
            return Err(own_files_refusal(&file.path));
        }
        let body = match step {
            RevertStep::Restore { revision } => Some(revision),
            RevertStep::MoveBack { from, overwritten } => {
                let to = Path::new(from);
                if own.holds(to, true) || own.holds_entry(to, || std::fs::read(path)) {
                    return Err(own_files_refusal(from));
                }
                overwritten.as_ref()
            }
            _ => None,
        };
        let body = match body {
            Some(revision) => self.store.get_blob(revision).await,
            None => None,
        };
        if body.is_some_and(|body| own.holds_entry(path, || Ok(body))) {
            return Err(own_files_refusal(&file.path));
        }
        Ok(())
    }

    /// Before a revert: the before tree knows every file's body, hooked or
    /// not. Put the bodies into the blob store so the plan finds them under
    /// a stored revision like any hook-kept pre-image.
    async fn seed_before_from_tree(&self, mut turn: TurnRecord) -> TurnRecord {
        let Some((root, tree)) = turn
            .snapshot
            .as_ref()
            .and_then(|snapshot| Some((snapshot.root.clone(), snapshot.before.clone()?)))
        else {
            return turn;
        };
        let Some(repo) =
            SnapshotRepo::open(&self.repos_dir(), Path::new(&root), &self.store.dir).await
        else {
            return turn;
        };
        let rels: Vec<(usize, String)> = turn
            .files
            .iter()
            .enumerate()
            .filter_map(|(index, file)| rel_under(&root, &file.path).map(|rel| (index, rel)))
            .collect();
        let paths: Vec<String> = rels.iter().map(|(_, rel)| rel.clone()).collect();
        let bodies = repo
            .bodies(&tree, &paths, u64::MAX, self.store.snapshot_max_file_bytes)
            .await;
        // A full record may lack what put a file where a call read it (a
        // rename in the shell), and with it the file's old place. Removing
        // such a file would lose it, so the call's pre-image stays.
        let full = turn.files.len() >= MAX_FILES_PER_TURN;
        for (index, rel) in rels {
            let read_by_call = turn.files[index]
                .before
                .as_ref()
                .is_some_and(|before| before.revision.is_some());
            let image = match bodies.get(&rel) {
                Some(Body::Missing) if full && read_by_call => continue,
                Some(Body::Bytes(bytes)) => {
                    let revision = content_revision(bytes);
                    let stored = self.store.put_blob(&revision, bytes).await;
                    PreImage {
                        revision: Some(revision),
                        content: None,
                        truncated: false,
                        stored,
                        missing: false,
                        binary: false,
                    }
                }
                Some(Body::Missing) => PreImage {
                    revision: None,
                    content: None,
                    truncated: false,
                    stored: false,
                    missing: true,
                    binary: false,
                },
                // The tree says nothing about a path the snapshots leave out:
                // whether it existed is unknown, so a hook's pre-image stays,
                // and without one the revert must not remove the file.
                Some(Body::Excluded) if turn.files[index].before.is_none() => PreImage {
                    revision: None,
                    content: None,
                    truncated: true,
                    stored: false,
                    missing: false,
                    binary: false,
                },
                _ => continue,
            };
            turn.files[index].before = Some(image);
        }
        turn
    }

    async fn write_blob(&self, path: &str, revision: &str) -> Result<(), String> {
        let Some(body) = self.store.get_blob(revision).await else {
            return Err("the pre-image body is no longer in the store".into());
        };
        if let Some(parent) = Path::new(path).parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("create parent failed: {e}"))?;
        }
        let tmp = format!("{path}.iii-revert.tmp");
        tokio::fs::write(&tmp, &body)
            .await
            .map_err(|e| format!("write failed: {e}"))?;
        if let Err(e) = tokio::fs::rename(&tmp, path).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(format!("replace failed: {e}"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The turn targets are called with the `Observed` envelope: the turn
    /// event is its output.
    #[test]
    fn the_turn_event_is_read_from_the_envelope() {
        let envelope = crate::observed::envelope(
            "harness::on-turn-started",
            json!({
                "session_id": "s-1",
                "turn_id": "t-1",
                "message_preview": "hello",
                "parent": { "session_id": "p-1", "turn_id": "pt-1" },
            }),
        );
        let delivered: Delivered<TurnEvent> =
            serde_json::from_value(envelope).expect("the envelope parses");
        let event = delivered_event(delivered).unwrap_or_default();
        assert_eq!(event.session_id.as_deref(), Some("s-1"));
        assert_eq!(event.turn_id.as_deref(), Some("t-1"));
        assert_eq!(event.message_preview.as_deref(), Some("hello"));
        let parent = event.parent.expect("the parent is read");
        assert_eq!(parent.session_id.as_deref(), Some("p-1"));
    }

    fn log_in(dir: &Path) -> Arc<TurnLog> {
        Arc::new(TurnLog::new(
            TurnStore::new(dir.join("turns"), 1024 * 1024).with_snapshot_min_free_bytes(0),
        ))
    }

    /// The Timeline lists turns again only when told: a stored record must
    /// call `shell::turns::on-changed` for its session, once per window.
    #[tokio::test]
    async fn a_stored_record_calls_the_session_turns_feed() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(dir.path());
        let feed = crate::turn_events::TurnsChanged::new(None);
        feed.observe_for_test();
        log.notify_changes(feed.clone());
        log.on_turn_started("s1", "t1").await.unwrap();
        log.on_turn_started("s2", "t1").await.unwrap();
        log.on_turn_completed("s1", "t1").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let mut fired = feed.fired_sessions();
        fired.sort();
        assert_eq!(fired, ["s1", "s2"]);
    }

    #[test]
    fn the_post_call_reply_carries_the_moved_root_only_when_there_is_one() {
        assert_eq!(
            serde_json::to_value(HookOutput::moved_to(Some("/repo.feat".into()))).unwrap(),
            json!({ "decision": "continue", "mutations": { "fs_scope": { "root": "/repo.feat" } } })
        );
        assert_eq!(
            serde_json::to_value(HookOutput::moved_to(None)).unwrap(),
            json!({ "decision": "continue" })
        );
    }

    fn call(function_id: &str, arguments: Value) -> HookCall {
        HookCall {
            id: String::new(),
            function_id: function_id.to_string(),
            arguments,
        }
    }

    fn hook(session: &str, turn: &str, c: HookCall, root: &str, failed: bool) -> HookInput {
        HookInput {
            metadata: Some(json!({ "fs_scope": { "root": root } })),
            call: Some(c),
            session_id: Some(session.to_string()),
            turn_id: Some(turn.to_string()),
            result: Some(HookResult {
                is_error: failed,
                details: Value::Null,
            }),
        }
    }

    #[test]
    fn observed_never_overwrites_a_hook_record() {
        let mut turn = TurnRecord {
            turn_id: "t1".into(),
            started_at: 1,
            ended_at: None,
            title: None,
            snapshot: None,
            files: vec![FileRecord {
                path: "/w/a.txt".into(),
                root: Some("/w".into()),
                kind: "created".into(),
                cause: "coder::create-file".into(),
                first_seen: 1,
                last_seen: 1,
                from: None,
                before: Some(PreImage {
                    revision: Some("sha256:aa".into()),
                    content: None,
                    truncated: false,
                    missing: false,
                    binary: false,
                    stored: true,
                }),
                after_revision: Some("sha256:bb".into()),
                agent: None,
                after: None,
            }],
        };
        record_observed(&mut turn, "/w/a.txt".into(), "/w", "modified", 9, None);
        let file = &turn.files[0];
        assert_eq!(file.cause, "coder::create-file");
        assert_eq!(file.kind, "created");
        assert_eq!(file.after_revision.as_deref(), Some("sha256:bb"));
        assert!(file.before.is_some());
        assert_eq!(file.last_seen, 9);
    }

    #[test]
    fn observed_records_a_new_path_without_pre_image() {
        let mut turn = TurnRecord {
            turn_id: "t1".into(),
            started_at: 1,
            ended_at: None,
            title: None,
            snapshot: None,
            files: Vec::new(),
        };
        record_observed(&mut turn, "/w/gen.txt".into(), "/w", "created", 5, None);
        record_observed(&mut turn, "/w/gen.txt".into(), "/w", "deleted", 8, None);
        let file = &turn.files[0];
        assert_eq!(file.cause, "observed");
        assert_eq!(file.kind, "deleted");
        assert!(file.before.is_none());
        assert_eq!(file.first_seen, 5);
        assert_eq!(file.last_seen, 8);
    }

    #[test]
    fn touches_covers_single_and_batch_verbs() {
        let kinds = |c: HookCall| {
            touches(&c, None)
                .into_iter()
                .map(|t| (t.path, t.kind, t.from))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(call("shell::fs::write", json!({ "path": "a.txt" }))),
            vec![("a.txt".into(), "modified", None)]
        );
        assert_eq!(
            kinds(call(
                "coder::create-file",
                json!({ "files": [{ "path": "n.rs" }, { "path": "m.rs" }] })
            )),
            vec![
                ("n.rs".into(), "created", None),
                ("m.rs".into(), "created", None)
            ]
        );
        assert_eq!(
            kinds(call("coder::delete-file", json!({ "paths": ["a", "b"] }))),
            vec![("a".into(), "deleted", None), ("b".into(), "deleted", None)]
        );
        assert_eq!(
            kinds(call(
                "coder::move",
                json!({ "files": [{ "from": "a", "to": "b" }] })
            )),
            vec![("b".into(), "moved", Some("a".into()))]
        );
        assert_eq!(
            kinds(call("shell::fs::mv", json!({ "src": "a", "dst": "b" }))),
            vec![("b".into(), "moved", Some("a".into()))]
        );
        assert_eq!(
            kinds(call(
                "shell::fs::sed",
                json!({ "files": ["a", "b"], "pattern": "x", "replacement": "y" })
            )),
            vec![
                ("a".into(), "modified", None),
                ("b".into(), "modified", None)
            ]
        );
        assert!(touches(&call("shell::fs::read", json!({ "path": "a" })), None).is_empty());
        assert!(
            touches(
                &call("shell::fs::chmod", json!({ "path": "a", "mode": "0644" })),
                None
            )
            .is_empty()
        );
        assert!(touches(&call("shell::exec", json!({ "command": "sed" })), None).is_empty());
        assert!(touches(&call("shell::fs::write", json!({})), None).is_empty());
    }

    #[test]
    fn absolute_path_joins_relative_to_the_session_root() {
        assert_eq!(absolute_path("/x/y", Some("/r")), "/x/y");
        assert_eq!(absolute_path("y", Some("/r")), "/r/y");
        assert_eq!(absolute_path("y", Some(".")), "y");
        assert_eq!(absolute_path("y", None), "y");
    }

    #[test]
    fn session_ids_become_safe_file_stems() {
        assert_eq!(session_file_stem("s_abc-123.x"), "s_abc-123.x");
        assert!(session_file_stem("../etc/passwd").starts_with("h-"));
        assert!(session_file_stem("").starts_with("h-"));
        assert!(session_file_stem(".hidden").starts_with("h-"));
        assert!(session_file_stem("a/b").starts_with("h-"));
    }

    #[test]
    fn record_file_folds_kinds_and_keeps_the_first_pre_image() {
        let mut turn = TurnRecord {
            turn_id: "t".into(),
            started_at: 1,
            ended_at: None,
            title: None,
            snapshot: None,
            files: Vec::new(),
        };
        let before = PreImage {
            revision: Some("sha256:old".into()),
            content: None,
            truncated: false,
            stored: true,
            missing: false,
            binary: false,
        };
        let change = |kind: &str, before: Option<PreImage>, at: u64| FileRecord {
            path: "/r/a".into(),
            root: Some("/r".into()),
            kind: kind.into(),
            cause: "shell::fs::write".into(),
            first_seen: at,
            last_seen: at,
            from: None,
            before,
            after_revision: Some(format!("sha256:{at}")),
            agent: None,
            after: None,
        };
        record_file(&mut turn, change("created", None, 1));
        record_file(&mut turn, change("modified", Some(before.clone()), 2));
        assert_eq!(turn.files.len(), 1);
        assert_eq!(turn.files[0].kind, "created");
        assert_eq!(turn.files[0].before, Some(before));
        assert_eq!(turn.files[0].after_revision.as_deref(), Some("sha256:2"));
        record_file(&mut turn, change("deleted", None, 3));
        assert_eq!(turn.files[0].kind, "deleted");
        record_file(&mut turn, change("created", None, 4));
        assert_eq!(turn.files[0].kind, "modified");
    }

    fn edit(path: &str, at: u64) -> FileRecord {
        FileRecord {
            path: path.into(),
            root: Some("/r".into()),
            kind: "modified".into(),
            cause: "coder::update-file".into(),
            first_seen: at,
            last_seen: at,
            from: None,
            before: None,
            after_revision: Some(format!("sha256:{at}")),
            agent: None,
            after: None,
        }
    }

    #[test]
    fn a_big_deletion_leaves_room_for_the_edits_after_it() {
        let mut turn = TurnRecord {
            turn_id: "t".into(),
            started_at: 1,
            ended_at: None,
            title: None,
            snapshot: None,
            files: Vec::new(),
        };
        let gone = |i: usize| format!("/r/generated/{i}.js");
        for i in 0..(MAX_FILES_PER_TURN + 50) {
            record_observed(&mut turn, gone(i), "/r", "deleted", 2, None);
        }
        assert_eq!(turn.files.len(), MAX_FILES_PER_TURN);

        // A file the watch saw first stays one record, now the call's.
        record_file(&mut turn, edit(&gone(0), 3));
        assert_eq!(turn.files.len(), MAX_FILES_PER_TURN);
        assert_eq!(turn.files[0].cause, "coder::update-file");

        for i in 1..(MAX_FILES_PER_TURN + 50) {
            record_file(&mut turn, edit(&format!("/r/src/{i}.rs"), 4));
        }
        record_observed(&mut turn, "/r/src/b.rs".into(), "/r", "created", 5, None);
        // Every deletion is still there, and the calls' own limit holds.
        let paths: Vec<_> = turn.files.iter().map(|f| f.path.clone()).collect();
        let mut expected: Vec<_> = (0..MAX_FILES_PER_TURN).map(gone).collect();
        expected.extend((1..MAX_FILES_PER_TURN).map(|i| format!("/r/src/{i}.rs")));
        assert_eq!(paths, expected);
    }

    /// A running turn in `dir/work`, its record full of files the watch saw
    /// go. `None` without git, which the trees around a turn need.
    async fn full_turn(dir: &Path) -> Option<(Arc<TurnLog>, PathBuf)> {
        let root = dir.join("work");
        std::fs::create_dir_all(&root).unwrap();
        if git_in(&root, &["--version"]).await.is_none() {
            eprintln!("git is not available; skipping");
            return None;
        }
        let root = std::fs::canonicalize(&root).unwrap();
        std::fs::create_dir(root.join("old")).unwrap();
        std::fs::write(root.join("old/b.js"), "b").unwrap();
        std::fs::write(root.join("a.js"), "before the edit").unwrap();
        let log = log_in(dir);
        let root_s = root.to_string_lossy();
        log.on_turn_started("s1", "t1").await.unwrap();
        log.on_pre_turn(turn_hook("s1", "t1", &root_s)).await;
        let gone = (0..MAX_FILES_PER_TURN)
            .map(|i| (format!("{root_s}/generated/{i}.js"), "deleted"))
            .collect();
        log.fold_observed("s1", "t1", &root_s, gone).await;
        let turn = log.load("s1").await.unwrap().turns[0].clone();
        assert!(turn.snapshot.is_some_and(|s| s.before.is_some()));
        assert_eq!(turn.files.len(), MAX_FILES_PER_TURN);
        Some((log, root))
    }

    /// One call of the agent, with what it does on disk between its hooks.
    async fn run_call(log: &TurnLog, root: &Path, c: HookCall, act: impl FnOnce()) {
        let root = root.to_string_lossy();
        log.on_pre_call(hook("s1", "t1", c.clone(), &root, false))
            .await;
        act();
        log.on_post_call(hook("s1", "t1", c, &root, false)).await;
    }

    #[tokio::test]
    async fn revert_keeps_a_file_whose_rename_a_full_record_left_out() {
        for delete in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let Some((log, root)) = full_turn(dir.path()).await else {
                return;
            };
            let (old, new) = (root.join("a.js"), root.join("a.ts"));
            std::fs::rename(&old, &new).unwrap();
            let seen = vec![
                (old.to_string_lossy().into_owned(), "deleted"),
                (new.to_string_lossy().into_owned(), "created"),
            ];
            log.fold_observed("s1", "t1", &root.to_string_lossy(), seen)
                .await;
            if delete {
                let c = call("coder::delete-file", json!({ "paths": ["a.ts"] }));
                run_call(&log, &root, c, || std::fs::remove_file(&new).unwrap()).await;
            } else {
                let c = call(
                    "coder::update-file",
                    json!({ "files": [{ "path": "a.ts" }] }),
                );
                run_call(&log, &root, c, || std::fs::write(&new, "after").unwrap()).await;
            }
            let turn = log.load("s1").await.unwrap().turns[0].clone();
            assert_eq!(turn.files.len(), MAX_FILES_PER_TURN + 1);

            log.revert("s1", "t1", None, &|_| Ok(()), None)
                .await
                .unwrap();
            assert_eq!(
                std::fs::read_to_string(&new).ok().as_deref(),
                Some("before the edit"),
                "deleted by the call: {delete}"
            );
        }
    }

    #[tokio::test]
    async fn revert_skips_a_folder_a_call_removed_in_a_full_record() {
        let dir = tempfile::tempdir().unwrap();
        let Some((log, root)) = full_turn(dir.path()).await else {
            return;
        };
        let c = call("shell::fs::rm", json!({ "path": "old" }));
        run_call(&log, &root, c, || {
            std::fs::remove_dir_all(root.join("old")).unwrap()
        })
        .await;

        let out = log
            .revert("s1", "t1", None, &|_| Ok(()), None)
            .await
            .unwrap();
        assert_eq!(out.results.len(), MAX_FILES_PER_TURN + 1);
        assert_eq!(out.failed, 0);
    }

    #[tokio::test]
    async fn a_full_record_adopts_no_project_files() {
        let dir = tempfile::tempdir().unwrap();
        let Some((log, _)) = full_turn(dir.path()).await else {
            return;
        };
        let project = dir.path().join("copy");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("a.js"), "a copy").unwrap();
        let found = log
            .adopt_root("s1", "t1", &project.to_string_lossy())
            .await
            .unwrap();
        assert_eq!(found, 1);
        let turn = log.load("s1").await.unwrap().turns[0].clone();
        assert_eq!(turn.files.len(), MAX_FILES_PER_TURN);
    }

    #[test]
    fn budgets_drop_oldest_turns() {
        let mut record = SessionRecord::default();
        for i in 0..(MAX_TURNS_PER_SESSION + 3) {
            record.turns.push(TurnRecord {
                turn_id: format!("t{i}"),
                started_at: i as u64,
                ended_at: None,
                title: None,
                snapshot: None,
                files: Vec::new(),
            });
        }
        enforce_budgets(&mut record);
        assert_eq!(record.turns.len(), MAX_TURNS_PER_SESSION);
        assert_eq!(record.turns[0].turn_id, "t3");
    }

    fn turn_hook(session: &str, turn: &str, root: &str) -> HookInput {
        HookInput {
            metadata: Some(json!({ "fs_scope": { "root": root } })),
            call: None,
            session_id: Some(session.to_string()),
            turn_id: Some(turn.to_string()),
            result: None,
        }
    }

    #[tokio::test]
    async fn retention_releases_refs_after_the_workspace_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("workspace");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("file.txt"), "kept in the snapshot").unwrap();
        let log = log_in(dir.path());
        log.on_pre_turn(turn_hook("session", "old", root.to_str().unwrap()))
            .await;
        let repo = std::fs::read_dir(log.repos_dir())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(
            git_in(&repo, &["for-each-ref", "refs/turns"])
                .await
                .unwrap()
                .contains("/old/")
        );
        std::fs::remove_dir_all(&root).unwrap();
        for i in 0..MAX_TURNS_PER_SESSION {
            log.on_turn_started("session", &format!("new-{i}"))
                .await
                .unwrap();
        }
        // Updating a session commits the record without running Git cleanup.
        assert!(
            git_in(&repo, &["for-each-ref", "refs/turns"])
                .await
                .unwrap()
                .contains("/old/")
        );
        log.reconcile_snapshots(|_| async { Ok(true) })
            .await
            .unwrap();
        assert!(!repo.exists());
    }

    #[tokio::test]
    async fn changing_a_turns_workspace_releases_the_previous_roots_refs() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        for root in [&old, &new] {
            std::fs::create_dir(root).unwrap();
            std::fs::write(root.join("file.txt"), "snapshot").unwrap();
        }
        let log = log_in(dir.path());
        log.on_pre_turn(turn_hook("session", "turn", old.to_str().unwrap()))
            .await;
        let old_repo = std::fs::read_dir(log.repos_dir())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        log.on_post_turn(turn_hook("session", "turn", new.to_str().unwrap()))
            .await;
        log.reconcile_snapshots(|_| async { Ok(true) })
            .await
            .unwrap();
        assert!(!old_repo.exists());
        let record = log.load("session").await.unwrap();
        let snapshot = record.turns[0].snapshot.as_ref().unwrap();
        assert_eq!(snapshot.root, new.canonicalize().unwrap().to_string_lossy());
        assert!(snapshot.after.is_some());
    }

    /// git in `root`, with the developer's own config out of the way.
    async fn git_in(root: &Path, args: &[&str]) -> Option<String> {
        let out = tokio::process::Command::new("git")
            .current_dir(root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "iii")
            .env("GIT_AUTHOR_EMAIL", "iii@test")
            .env("GIT_COMMITTER_NAME", "iii")
            .env("GIT_COMMITTER_EMAIL", "iii@test")
            .args(args)
            .output()
            .await
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// The `post_turn` envelope carries the turn's result under `result`,
    /// whatever JSON the turn produced; a hook input that only accepts the
    /// `{ is_error }` shape of a call result rejects the whole envelope,
    /// and the harness skips the hook fail-open: no after tree, ever.
    #[test]
    fn turn_hook_envelopes_deserialize_whatever_result_they_carry() {
        for result in [
            json!("the assistant's closing text"),
            json!(["a", "list"]),
            json!(42),
            json!({ "summary": "an object without is_error" }),
        ] {
            let input: HookInput = serde_json::from_value(json!({
                "point": "post_turn",
                "session_id": "s1",
                "turn_id": "t1",
                "step": 3,
                "depth": 0,
                "metadata": { "fs_scope": { "root": "/w" } },
                "result": result,
            }))
            .unwrap_or_else(|e| panic!("post_turn envelope with result {result}: {e}"));
            assert_eq!(input.turn_id.as_deref(), Some("t1"));
            assert!(!input.result.unwrap_or_default().is_error);
        }
        let failed: HookInput = serde_json::from_value(json!({
            "point": "post_call",
            "session_id": "s1",
            "turn_id": "t1",
            "result": { "function_call_id": "c1", "is_error": true },
        }))
        .unwrap();
        assert!(failed.result.unwrap().is_error);
    }

    /// The watcher calls a truncating write to an existing file a creation
    /// (FSEvents). When the snapshots leave that file out, nothing proves it
    /// did not exist, so the revert reports it unavailable instead of
    /// removing it.
    #[tokio::test]
    async fn revert_never_removes_a_left_out_file_the_watcher_called_created() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        if git_in(&root, &["--version"]).await.is_none() {
            eprintln!("git is not available; skipping");
            return;
        }
        let root = std::fs::canonicalize(&root).unwrap();
        let root_s = root.to_string_lossy().into_owned();
        let big = root.join("big.db");
        std::fs::write(&big, vec![b'a'; 64]).unwrap();
        let log = Arc::new(TurnLog::new(
            TurnStore::new(dir.path().join("turns"), 1024 * 1024)
                .with_snapshot_min_free_bytes(0)
                .with_snapshot_max_file_bytes(32),
        ));

        log.on_turn_started("s1", "t1").await.unwrap();
        log.on_pre_turn(turn_hook("s1", "t1", &root_s)).await;
        std::fs::write(&big, vec![b'b'; 64]).unwrap();
        log.fold_observed(
            "s1",
            "t1",
            &root_s,
            vec![(big.to_string_lossy().into_owned(), "created")],
        )
        .await;
        log.on_post_turn(turn_hook("s1", "t1", &root_s)).await;
        log.on_turn_completed("s1", "t1").await.unwrap();

        let out = log
            .revert("s1", "t1", None, &|_| Ok(()), None)
            .await
            .unwrap();
        assert!(big.exists(), "the revert removed a file that existed");
        let result = out
            .results
            .iter()
            .find(|result| result.path == big.to_string_lossy())
            .unwrap();
        assert_eq!(result.action, "unavailable", "{:?}", out.results);
    }

    /// A file the snapshots leave out (here: over the size cap) has no side
    /// in the trees. A revert must not read that as "did not exist" and
    /// delete a file the turn only modified, and the timeline must not call
    /// it created.
    #[tokio::test]
    async fn revert_never_deletes_a_file_the_snapshots_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        if git_in(&root, &["--version"]).await.is_none() {
            eprintln!("git is not available; skipping");
            return;
        }
        let root = std::fs::canonicalize(&root).unwrap();
        let root_s = root.to_string_lossy().into_owned();
        let big = root.join("big.db");
        std::fs::write(&big, vec![b'a'; 64]).unwrap();
        let log = Arc::new(TurnLog::new(
            TurnStore::new(dir.path().join("turns"), 1024 * 1024)
                .with_snapshot_min_free_bytes(0)
                .with_snapshot_max_file_bytes(32),
        ));

        log.on_turn_started("s1", "t1").await.unwrap();
        log.on_pre_turn(turn_hook("s1", "t1", &root_s)).await;
        std::fs::write(&big, vec![b'b'; 64]).unwrap();
        log.fold_observed(
            "s1",
            "t1",
            &root_s,
            vec![(big.to_string_lossy().into_owned(), "modified")],
        )
        .await;
        log.on_post_turn(turn_hook("s1", "t1", &root_s)).await;
        log.on_turn_completed("s1", "t1").await.unwrap();

        let record = log.load("s1").await.unwrap();
        let turn = record.turns[0].clone();
        assert!(
            turn.snapshot.as_ref().is_some_and(|s| s.before.is_some()),
            "trees kept"
        );
        let inflated = log.inflate(&record, turn).await;
        let file = inflated
            .files
            .iter()
            .find(|file| file.path == big.to_string_lossy())
            .unwrap();
        assert_eq!(file.kind, "modified");
        assert!(
            !file.before.as_ref().is_some_and(|image| image.missing),
            "a left-out file is not a file that did not exist"
        );

        let out = log
            .revert("s1", "t1", None, &|_| Ok(()), None)
            .await
            .unwrap();
        assert!(
            big.exists(),
            "the revert deleted a file the turn only modified"
        );
        assert_eq!(std::fs::read(&big).unwrap(), vec![b'b'; 64]);
        assert!(
            out.results.iter().all(|result| result.action != "removed"),
            "{:?}",
            out.results
        );
    }

    #[tokio::test]
    async fn tree_snapshots_give_exact_sides_to_writes_the_hooks_never_saw() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        if git_in(&root, &["init", "-q"]).await.is_none() {
            eprintln!("git is not available; skipping");
            return;
        }
        let root = std::fs::canonicalize(&root).unwrap();
        let root_s = root.to_string_lossy().into_owned();
        let a = root.join("a.txt");
        std::fs::write(&a, "v1\n").unwrap();
        assert!(git_in(&root, &["add", "-A"]).await.is_some());
        assert!(
            git_in(
                &root,
                &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "init"]
            )
            .await
            .is_some()
        );
        let log = log_in(dir.path());

        log.on_turn_started("s1", "t1").await.unwrap();
        log.on_pre_turn(turn_hook("s1", "t1", &root_s)).await;
        // Writes no hook saw: a patch applied by hand and a file born.
        std::fs::write(&a, "v2\n").unwrap();
        let born = root.join("new.txt");
        std::fs::write(&born, "born\n").unwrap();
        log.fold_observed(
            "s1",
            "t1",
            &root_s,
            vec![
                // FSEvents calls a truncating write to an existing file a
                // creation; the tree knows better.
                (a.to_string_lossy().into_owned(), "created"),
                (born.to_string_lossy().into_owned(), "created"),
            ],
        )
        .await;
        log.on_post_turn(turn_hook("s1", "t1", &root_s)).await;
        // A sub-agent still at work after the parent's after photo: its
        // file is credited to the turn but is not in the tree.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let late = root.join("late.txt");
        std::fs::write(&late, "late\n").unwrap();
        log.fold_observed(
            "s1",
            "t1",
            &root_s,
            vec![(late.to_string_lossy().into_owned(), "created")],
        )
        .await;
        log.on_turn_completed("s1", "t1").await.unwrap();

        let record = log.load("s1").await.unwrap();
        let turn = record.turns[0].clone();
        let snapshot = turn.snapshot.as_ref().expect("trees kept");
        assert!(snapshot.before.is_some() && snapshot.after.is_some());
        assert!(snapshot.before_at.unwrap() <= snapshot.after_at.unwrap());
        let inflated = log.inflate(&record, turn).await;
        let side = |path: &Path, after: bool| -> PreImage {
            let file = inflated
                .files
                .iter()
                .find(|file| file.path == path.to_string_lossy())
                .unwrap();
            if after { &file.after } else { &file.before }
                .clone()
                .unwrap()
        };
        assert_eq!(side(&a, false).content.as_deref(), Some("v1\n"));
        assert_eq!(side(&a, true).content.as_deref(), Some("v2\n"));
        assert_eq!(
            inflated
                .files
                .iter()
                .find(|file| file.path == a.to_string_lossy())
                .unwrap()
                .kind,
            "modified"
        );
        assert!(side(&born, false).missing);
        assert_eq!(side(&born, true).content.as_deref(), Some("born\n"));
        let late_record = inflated
            .files
            .iter()
            .find(|file| file.path == late.to_string_lossy())
            .unwrap();
        assert!(late_record.before.as_ref().unwrap().missing);
        assert!(
            late_record.after.is_none(),
            "the working copy is the after side of a late write"
        );

        // The revert reads the same tree: the hand-made patch is undone too.
        let out = log
            .revert("s1", "t1", None, &|_| Ok(()), None)
            .await
            .unwrap();
        assert_eq!(out.failed, 0, "{:?}", out.results);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "v1\n");
        assert!(!born.exists());
        assert!(!late.exists());

        // The developer's repository was only read: a clean status, no refs.
        assert_eq!(
            git_in(&root, &["status", "--porcelain"]).await.as_deref(),
            Some("")
        );
        assert_eq!(
            git_in(&root, &["for-each-ref", "refs/turns"])
                .await
                .as_deref(),
            Some("")
        );
    }

    #[tokio::test]
    async fn pre_then_post_records_the_exact_pre_image_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        let root_s = root.to_string_lossy().into_owned();
        let file = root.join("note.md");
        std::fs::write(&file, "before\n").unwrap();
        let log = log_in(dir.path());

        log.on_turn_started("s1", "t1").await.unwrap();
        log.on_pre_call(hook(
            "s1",
            "t1",
            call("shell::fs::write", json!({ "path": "note.md" })),
            &root_s,
            false,
        ))
        .await;
        std::fs::write(&file, "after\n").unwrap();
        log.on_post_call(hook(
            "s1",
            "t1",
            call("shell::fs::write", json!({ "path": "note.md" })),
            &root_s,
            false,
        ))
        .await;
        log.on_turn_completed("s1", "t1").await.unwrap();

        let record = log.load("s1").await.unwrap();
        assert_eq!(record.turns.len(), 1);
        let stored = &record.turns[0];
        assert!(stored.ended_at.is_some());
        assert_eq!(stored.files.len(), 1);
        let f = &stored.files[0];
        assert_eq!(f.path, file.to_string_lossy());
        assert_eq!(f.kind, "modified");
        assert_eq!(f.cause, "shell::fs::write");
        let before = f.before.as_ref().unwrap();
        assert!(before.stored);
        assert!(before.content.is_none(), "bodies never live in the record");
        assert_eq!(
            before.revision.as_deref(),
            Some(content_revision(b"before\n").as_str())
        );
        assert_eq!(
            f.after_revision.as_deref(),
            Some(content_revision(b"after\n").as_str())
        );

        let inflated = log.inflate(&record, stored.clone()).await;
        assert_eq!(
            inflated.files[0]
                .before
                .as_ref()
                .unwrap()
                .content
                .as_deref(),
            Some("before\n")
        );
        assert!(dir.path().join("turns/sessions/s1.json").is_file());
        assert!(dir.path().join("turns/objects").is_dir());
    }

    #[tokio::test]
    async fn failed_calls_and_missing_files_are_handled() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        let root_s = root.to_string_lossy().into_owned();
        let log = log_in(dir.path());
        let create = || {
            call(
                "coder::create-file",
                json!({ "files": [{ "path": "new.txt" }] }),
            )
        };
        log.on_pre_call(hook("s", "t", create(), &root_s, false))
            .await;
        log.on_post_call(hook("s", "t", create(), &root_s, true))
            .await;
        assert!(log.load("s").await.unwrap().turns.is_empty());

        log.on_pre_call(hook("s", "t", create(), &root_s, false))
            .await;
        std::fs::write(root.join("new.txt"), "x").unwrap();
        log.on_post_call(hook("s", "t", create(), &root_s, false))
            .await;
        let record = log.load("s").await.unwrap();
        let f = &record.turns[0].files[0];
        assert_eq!(f.kind, "created");
        assert!(f.before.as_ref().unwrap().missing);
        assert!(!f.before.as_ref().unwrap().stored);
        assert!(f.after_revision.is_some());
    }

    #[tokio::test]
    async fn scaffold_worker_records_the_files_its_result_lists() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        let file = root.join("workers/orders/src/index.ts");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let root_s = root.to_string_lossy().into_owned();
        let path = file.to_string_lossy().into_owned();
        let log = log_in(dir.path());
        let scaffold = || {
            call(
                "coder::scaffold-worker",
                json!({ "template": "worker-node-ade", "name": "orders" }),
            )
        };
        // The request names no file: only the result does.
        assert!(touches(&scaffold(), None).is_empty());

        log.on_pre_call(hook("s", "t", scaffold(), &root_s, false))
            .await;
        std::fs::write(&file, "export {}\n").unwrap();
        let mut post = hook("s", "t", scaffold(), &root_s, false);
        post.result = Some(HookResult {
            is_error: false,
            details: json!({
                "directory": root.join("workers/orders").to_string_lossy(),
                "files": [{ "path": path, "bytes": 10, "revision": "sha256:00" }]
            }),
        });
        log.on_post_call(post).await;

        let record = log.load("s").await.unwrap();
        let f = &record.turns[0].files[0];
        assert_eq!(f.path, path);
        assert_eq!(f.kind, "created");
        assert_eq!(f.cause, "coder::scaffold-worker");
        assert!(f.after_revision.is_some());
    }

    #[tokio::test]
    async fn blob_store_dedupes_and_prunes_oldest_past_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let store = TurnStore::new(dir.path().join("turns"), 1000).with_snapshot_min_free_bytes(0);
        let a = vec![b'a'; 400];
        let b = vec![b'b'; 400];
        let c = vec![b'c'; 400];
        let ra = content_revision(&a);
        let rb = content_revision(&b);
        let rc = content_revision(&c);
        assert!(store.put_blob(&ra, &a).await);
        assert!(store.put_blob(&ra, &a).await);
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(store.put_blob(&rb, &b).await);
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(store.put_blob(&rc, &c).await);
        assert!(store.get_blob(&ra).await.is_none(), "oldest blob pruned");
        assert!(store.get_blob(&rc).await.is_some());
        assert!(store.get_blob("sha256:zz").await.is_none());
        assert!(!store.put_blob("bogus", &a).await);
    }

    #[tokio::test]
    async fn hooks_without_a_turn_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(dir.path());
        log.on_post_call(HookInput {
            call: Some(call("shell::fs::write", json!({ "path": "/tmp/x" }))),
            ..HookInput::default()
        })
        .await;
        assert!(!dir.path().join("turns").exists());
    }

    #[tokio::test]
    async fn adopted_new_project_files_join_the_existing_turn() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        let log = log_in(dir.path());
        log.on_turn_started("session", "turn").await.unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(root.join("test")).unwrap();
        std::fs::write(root.join("package.json"), "{}\n").unwrap();
        std::fs::write(root.join("src/index.js"), "export const value = 1\n").unwrap();
        std::fs::write(root.join("test/index.test.js"), "// test\n").unwrap();
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::write(root.join("node_modules/pkg/index.js"), "noise\n").unwrap();

        let recorded = log
            .adopt_root("session", "turn", root.to_str().unwrap())
            .await
            .unwrap();

        assert_eq!(recorded, 3);
        let record = log.load("session").await.unwrap();
        let files = &record.turns[0].files;
        assert_eq!(files.len(), 3);
        assert!(files.iter().all(|file| file.kind == "created"));
        assert!(
            files
                .iter()
                .all(|file| file.before.as_ref().is_some_and(|before| before.missing))
        );
        assert!(
            files
                .iter()
                .all(|file| file.cause == "ade::working-directory::propose")
        );
        assert!(!files.iter().any(|file| file.path.contains("node_modules")));
    }

    fn record(
        path: &str,
        kind: &str,
        before: Option<PreImage>,
        from: Option<&str>,
        at: u64,
    ) -> FileRecord {
        FileRecord {
            path: path.into(),
            root: None,
            kind: kind.into(),
            cause: "coder::update-file".into(),
            first_seen: at,
            last_seen: at,
            from: from.map(String::from),
            before,
            after_revision: None,
            agent: None,
            after: None,
        }
    }

    fn stored(revision: &str) -> PreImage {
        PreImage {
            revision: Some(revision.into()),
            content: None,
            truncated: false,
            stored: true,
            missing: false,
            binary: false,
        }
    }

    #[test]
    fn revert_step_is_decided_from_the_record_alone() {
        let missing = PreImage {
            revision: None,
            content: None,
            truncated: false,
            stored: false,
            missing: true,
            binary: false,
        };
        assert_eq!(
            revert_step(&record(
                "/w/new.txt",
                "created",
                Some(missing.clone()),
                None,
                1
            )),
            RevertStep::Remove
        );
        assert_eq!(
            revert_step(&record(
                "/w/gone.txt",
                "deleted",
                Some(missing.clone()),
                None,
                1
            )),
            RevertStep::Skip
        );
        assert_eq!(
            revert_step(&record(
                "/w/a.txt",
                "modified",
                Some(stored("sha256:aa")),
                None,
                1
            )),
            RevertStep::Restore {
                revision: "sha256:aa".into()
            }
        );
        assert_eq!(
            revert_step(&record("/w/b.txt", "modified", None, None, 1)),
            RevertStep::Unavailable(
                "no pre-image was recorded for this change (observed through the watcher)"
            )
        );
        let unstored = PreImage {
            stored: false,
            ..stored("sha256:bb")
        };
        assert!(matches!(
            revert_step(&record("/w/c.txt", "deleted", Some(unstored), None, 1)),
            RevertStep::Unavailable(_)
        ));
        assert_eq!(
            revert_step(&record(
                "/w/e.txt",
                "moved",
                Some(missing),
                Some("/w/d.txt"),
                1
            )),
            RevertStep::MoveBack {
                from: "/w/d.txt".into(),
                overwritten: None
            }
        );
    }

    #[tokio::test]
    async fn revert_restores_removes_and_moves_back_from_the_blob_store() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let log = log_in(dir.path());
        let p = |name: &str| ws.join(name).display().to_string();

        let old_a = b"old a".to_vec();
        let old_c = b"old c".to_vec();
        let ra = content_revision(&old_a);
        let rc = content_revision(&old_c);
        assert!(log.store.put_blob(&ra, &old_a).await);
        assert!(log.store.put_blob(&rc, &old_c).await);

        std::fs::write(ws.join("a.txt"), "new a").unwrap();
        std::fs::write(ws.join("b.txt"), "created").unwrap();
        std::fs::write(ws.join("e.txt"), "moved body").unwrap();
        std::fs::write(ws.join("keep.txt"), "untouched").unwrap();

        let missing = PreImage {
            revision: None,
            content: None,
            truncated: false,
            stored: false,
            missing: true,
            binary: false,
        };
        log.store
            .store(&SessionRecord {
                session_id: "s".into(),
                turns: vec![TurnRecord {
                    turn_id: "t1".into(),
                    started_at: 1,
                    ended_at: Some(9),
                    title: None,
                    snapshot: None,
                    files: vec![
                        record(&p("a.txt"), "modified", Some(stored(&ra)), None, 2),
                        record(&p("b.txt"), "created", Some(missing.clone()), None, 3),
                        record(&p("c.txt"), "deleted", Some(stored(&rc)), None, 4),
                        record(
                            &p("e.txt"),
                            "moved",
                            Some(missing.clone()),
                            Some(&p("d.txt")),
                            5,
                        ),
                        record(&p("keep.txt"), "modified", None, None, 6),
                    ],
                }],
            })
            .await
            .unwrap();

        let allow = |_: &str| Ok(());
        let out = log.revert("s", "t1", None, &allow, None).await.unwrap();
        assert_eq!(out.results.len(), 5);
        assert_eq!(out.reverted, 4);
        assert_eq!(out.failed, 1);
        assert_eq!(std::fs::read_to_string(ws.join("a.txt")).unwrap(), "old a");
        assert!(!ws.join("b.txt").exists());
        assert_eq!(std::fs::read_to_string(ws.join("c.txt")).unwrap(), "old c");
        assert!(!ws.join("e.txt").exists());
        assert_eq!(
            std::fs::read_to_string(ws.join("d.txt")).unwrap(),
            "moved body"
        );
        assert_eq!(
            std::fs::read_to_string(ws.join("keep.txt")).unwrap(),
            "untouched"
        );
        let failed = out.results.iter().find(|r| !r.success).unwrap();
        assert!(failed.path.ends_with("keep.txt"));
        assert_eq!(failed.action, "unavailable");

        // A subset revert touches only the named paths; a denied path fails
        // without touching disk.
        std::fs::write(ws.join("a.txt"), "new again").unwrap();
        let deny = |path: &str| {
            if path.ends_with("a.txt") {
                Err("denied".to_string())
            } else {
                Ok(())
            }
        };
        let out = log
            .revert("s", "t1", Some(&[p("a.txt")]), &deny, None)
            .await
            .unwrap();
        assert_eq!(out.results.len(), 1);
        assert_eq!(out.failed, 1);
        assert_eq!(
            std::fs::read_to_string(ws.join("a.txt")).unwrap(),
            "new again"
        );
        let out = log
            .revert("s", "t1", Some(&[p("a.txt")]), &allow, None)
            .await
            .unwrap();
        assert_eq!(out.reverted, 1);
        assert_eq!(std::fs::read_to_string(ws.join("a.txt")).unwrap(), "old a");
    }

    /// An agent's revert (the call carries the harness's scope) puts nothing
    /// back that only a person changes, neither by its path nor by what the
    /// file holds by now. The same click in the IDE page restores it.
    #[tokio::test]
    async fn an_agents_revert_leaves_own_files_alone() {
        use crate::filesystem_access::fixture;
        let project = fixture::project();
        let root = std::fs::canonicalize(project.path()).unwrap();
        let history = tempfile::tempdir().unwrap();
        let log = log_in(history.path());
        let p = |name: &str| root.join(name).display().to_string();
        let old = b"{\"before\": true}".to_vec();
        let entry = fixture::entry("default-harness").into_bytes();
        let (r_old, r_entry) = (content_revision(&old), content_revision(&entry));
        assert!(log.store.put_blob(&r_old, &old).await);
        assert!(log.store.put_blob(&r_entry, &entry).await);
        let missing = || {
            Some(PreImage {
                revision: None,
                content: None,
                truncated: false,
                stored: false,
                missing: true,
                binary: false,
            })
        };
        // One settings file was moved out and given a permission entry's id
        // there; two others get such a body back from the history.
        std::fs::write(root.join("notes/a.yaml"), &entry).unwrap();
        std::fs::write(root.join("notes/b.yaml"), "id: default-queue\n").unwrap();
        std::fs::write(root.join("notes/c.md"), "new").unwrap();
        let moved_out = p("config/default-state.yaml");
        let files = vec![
            record(
                &p("data/harness-projects.json"),
                "modified",
                Some(stored(&r_old)),
                None,
                2,
            ),
            record(
                &p("config/default-harness.yaml"),
                "created",
                missing(),
                None,
                3,
            ),
            record(&p("notes/a.yaml"), "moved", missing(), Some(&moved_out), 4),
            record(
                &p("config/default-queue.yaml"),
                "modified",
                Some(stored(&r_entry)),
                None,
                5,
            ),
            record(
                &p("config/default-cron.yaml"),
                "moved",
                Some(stored(&r_entry)),
                Some(&p("notes/cron.yaml")),
                6,
            ),
            record(&p("notes/c.md"), "modified", Some(stored(&r_old)), None, 7),
        ];
        std::fs::write(root.join("config/default-cron.yaml"), "id: default-cron\n").unwrap();
        log.store
            .store(&SessionRecord {
                session_id: "s".into(),
                turns: vec![TurnRecord {
                    turn_id: "t1".into(),
                    started_at: 1,
                    ended_at: Some(9),
                    title: None,
                    snapshot: None,
                    files,
                }],
            })
            .await
            .unwrap();

        let resolver = crate::code::path::PathResolver::new(&Default::default())
            .unwrap()
            .in_project(&root);
        let agent = fixture::agent(&root, &[], crate::fs::FsBoundary::Workspace);
        let before = fixture::everything(&root);
        let allow = |_: &str| Ok(());
        let own = resolver.own_files(agent.as_ref());
        let out = log.revert("s", "t1", None, &allow, own.as_ref()).await;
        let out = out.unwrap();
        let refused: Vec<_> = out.results.iter().filter(|r| !r.success).collect();
        assert_eq!(refused.len(), 5, "{:?}", out.results);
        for result in refused {
            let error = result.error.as_deref().unwrap();
            assert!(error.contains("only a person changes"), "{error}");
        }
        let mut after = fixture::everything(&root);
        assert_eq!(std::fs::read(root.join("notes/c.md")).unwrap(), old);
        after.insert(
            root.join("notes/c.md"),
            before[&root.join("notes/c.md")].clone(),
        );
        assert_eq!(after, before);

        let own = resolver.own_files(None);
        let out = log.revert("s", "t1", None, &allow, own.as_ref()).await;
        assert_eq!(out.unwrap().failed, 0);
        let projects = std::fs::read(root.join("data/harness-projects.json"));
        assert_eq!(projects.unwrap(), old);
    }

    #[tokio::test]
    async fn revert_of_an_unknown_turn_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(dir.path());
        let allow = |_: &str| Ok(());
        assert!(log.revert("s", "nope", None, &allow, None).await.is_err());
    }

    #[tokio::test]
    async fn child_agents_record_under_the_parent_turn_with_attribution() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        let root_s = root.to_string_lossy().into_owned();
        let log = log_in(dir.path());
        log.on_turn_opened("parent", "pt1", Some("  Build the login page  "), None)
            .await
            .unwrap();
        // The child's turn-started carries its parent link.
        log.on_turn_opened(
            "child",
            "ct1",
            Some("write the form"),
            Some(("parent", "pt1")),
        )
        .await
        .unwrap();
        let file = root.join("form.tsx");
        let mut input = hook(
            "child",
            "ct1",
            call(
                "coder::create-file",
                json!({ "files": [{ "path": "form.tsx" }] }),
            ),
            &root_s,
            false,
        );
        input.metadata = Some(json!({
            "fs_scope": { "root": root_s },
            "parent_session_id": "parent",
            "parent_turn_id": "pt1",
            "subagent_display": { "name": "Form writer" }
        }));
        log.on_pre_call(HookInput {
            result: None,
            ..hook_clone(&input)
        })
        .await;
        std::fs::write(&file, "<form/>\n").unwrap();
        log.on_post_call(input).await;

        let parent = log.load("parent").await.unwrap();
        assert_eq!(parent.turns.len(), 1);
        let turn = &parent.turns[0];
        assert_eq!(turn.title.as_deref(), Some("Build the login page"));
        assert_eq!(turn.files.len(), 1);
        let agent = turn.files[0].agent.as_ref().expect("child attribution");
        assert_eq!(agent.session_id, "child");
        assert_eq!(agent.name.as_deref(), Some("Form writer"));
        assert!(
            log.load("child").await.unwrap().turns.is_empty(),
            "children keep no record of their own"
        );

        // Closing the child closes nothing; closing the parent does.
        log.on_turn_closed("child", "ct1").await.unwrap();
        assert!(
            log.load("parent").await.unwrap().turns[0]
                .ended_at
                .is_none()
        );
        log.on_turn_closed("parent", "pt1").await.unwrap();
        assert!(
            log.load("parent").await.unwrap().turns[0]
                .ended_at
                .is_some()
        );
    }

    #[test]
    fn nested_children_resolve_to_the_top_level_turn() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(dir.path());
        log.link_parent("c1", "root", "rt");
        log.link_parent("c2", "c1", "c1t");
        assert_eq!(
            log.resolve_root("c2", "c2t"),
            RootTurn {
                session_id: "root".into(),
                turn_id: "rt".into()
            }
        );
        assert_eq!(
            log.resolve_root("root", "rt"),
            RootTurn {
                session_id: "root".into(),
                turn_id: "rt".into()
            }
        );
        // A later, different link never re-homes a known child.
        log.link_parent("c1", "other", "ot");
        assert_eq!(log.resolve_root("c1", "x").session_id, "root");
        assert!(log.is_child("c2"));
        assert!(!log.is_child("root"));
    }

    #[tokio::test]
    async fn observed_changes_of_a_child_land_in_the_parent_turn() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(dir.path());
        log.on_turn_opened("parent", "pt", Some("do it"), None)
            .await
            .unwrap();
        log.link_parent("child", "parent", "pt");
        log.fold_observed("child", "ct", "/w", vec![("/w/gen.txt".into(), "created")])
            .await;
        let parent = log.load("parent").await.unwrap();
        let file = &parent.turns[0].files[0];
        assert_eq!(file.path, "/w/gen.txt");
        assert_eq!(
            file.agent.as_ref().map(|a| a.session_id.as_str()),
            Some("child")
        );
        assert!(log.load("child").await.unwrap().turns.is_empty());
    }

    #[tokio::test]
    async fn inflate_fills_after_from_the_next_turn_that_kept_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(dir.path());
        let v1 = b"v1\n".to_vec();
        let v2 = b"v2\n".to_vec();
        let r1 = content_revision(&v1);
        let r2 = content_revision(&v2);
        assert!(log.store.put_blob(&r1, &v1).await);
        assert!(log.store.put_blob(&r2, &v2).await);
        let stored = |revision: &str| PreImage {
            revision: Some(revision.into()),
            content: None,
            truncated: false,
            stored: true,
            missing: false,
            binary: false,
        };
        let record = SessionRecord {
            session_id: "s".into(),
            turns: vec![
                TurnRecord {
                    turn_id: "t1".into(),
                    started_at: 1,
                    ended_at: Some(2),
                    title: Some("first".into()),
                    snapshot: None,
                    files: vec![record("/w/a.txt", "modified", Some(stored(&r1)), None, 1)],
                },
                TurnRecord {
                    turn_id: "t2".into(),
                    started_at: 3,
                    ended_at: Some(4),
                    title: None,
                    snapshot: None,
                    files: vec![record("/w/a.txt", "modified", Some(stored(&r2)), None, 3)],
                },
            ],
        };
        let first = log.inflate(&record, record.turns[0].clone()).await;
        let file = &first.files[0];
        assert_eq!(
            file.before.as_ref().unwrap().content.as_deref(),
            Some("v1\n")
        );
        assert_eq!(
            file.after.as_ref().unwrap().content.as_deref(),
            Some("v2\n")
        );
        let second = log.inflate(&record, record.turns[1].clone()).await;
        assert!(
            second.files[0].after.is_none(),
            "the newest turn's after is the working copy"
        );
    }

    #[tokio::test]
    async fn observed_change_claimed_by_another_session_is_not_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(dir.path());
        log.on_turn_opened("s1", "t1", Some("mine"), None)
            .await
            .unwrap();
        // Another chat's coder call is writing discovery.rs in the same root;
        // this session's workspace watch saw the write all the same.
        log.claim("/w/discovery.rs", "s2");
        log.fold_observed(
            "s1",
            "t1",
            "/w",
            vec![
                ("/w/discovery.rs".into(), "modified"),
                ("/w/mine.ts".into(), "modified"),
            ],
        )
        .await;
        let turn = &log.load("s1").await.unwrap().turns[0];
        let paths: Vec<&str> = turn.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["/w/mine.ts"]);
    }

    #[tokio::test]
    async fn own_claim_keeps_an_observed_change() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(dir.path());
        log.link_parent("child", "s1", "t1");
        // The parent's own call claimed it; the child's watch may still fold it.
        log.claim("/w/a.rs", "s1");
        log.fold_observed("child", "ct", "/w", vec![("/w/a.rs".into(), "modified")])
            .await;
        assert_eq!(log.load("s1").await.unwrap().turns[0].files.len(), 1);
    }

    #[test]
    fn claims_expire_and_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(dir.path());
        let t0 = 1_000_000;
        log.claim_at("/w/a.rs", "s2", t0);
        assert!(log.claimed_by_other_at("/w/a.rs", "s1", t0 + CLAIM_TTL_MS));
        assert!(!log.claimed_by_other_at("/w/a.rs", "s1", t0 + CLAIM_TTL_MS + 1));
        assert!(
            !log.claimed_by_other_at("/w/a.rs", "s2", t0),
            "one's own claim"
        );
        assert!(!log.claimed_by_other_at("/w/other.rs", "s1", t0));
        // A later touch by the same call extends the hold; a new claim
        // prunes the stale ones.
        log.claim_at("/w/a.rs", "s2", t0 + 2_000);
        assert!(log.claimed_by_other_at("/w/a.rs", "s1", t0 + CLAIM_TTL_MS + 1));
        log.claim_at("/w/b.rs", "s3", t0 + 10_000);
        assert_eq!(log.claims().len(), 1);
    }

    #[test]
    fn a_session_works_while_its_calls_run_and_shortly_after() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(dir.path());
        let t0 = 1_000_000;
        assert!(!log.is_working_at("s1", t0));
        log.begin_call("s1");
        assert!(
            log.is_working_at("s1", t0 + 60_000),
            "in flight, however long"
        );
        log.end_call_at("s1", t0);
        assert!(log.is_working_at("s1", t0 + ACTIVITY_GRACE_MS));
        assert!(!log.is_working_at("s1", t0 + ACTIVITY_GRACE_MS + 1));
        assert!(!log.is_working_at("s2", t0));
    }

    #[tokio::test]
    async fn turn_completion_clears_calls_left_in_flight() {
        let dir = tempfile::tempdir().unwrap();
        let log = log_in(dir.path());
        log.begin_call("s1");
        log.begin_call("s1");
        log.on_turn_completed("s1", "t1").await.unwrap();
        assert_eq!(log.activity().get("s1").map(|a| a.in_flight), Some(0));
        assert!(!log.is_working_at("s1", now_ms() + ACTIVITY_GRACE_MS + 1));
    }

    #[tokio::test]
    async fn hooks_claim_paths_and_track_the_root_session_at_work() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        let root_s = root.to_string_lossy().into_owned();
        let log = log_in(dir.path());
        log.link_parent("child", "parent", "pt");
        let file = root.join("gen.rs");
        let file_s = file.to_string_lossy().into_owned();

        // A call that names no path still marks the top-level session as working.
        let exec = hook(
            "child",
            "ct",
            call("shell::exec", json!({ "argv": ["make"] })),
            &root_s,
            false,
        );
        log.on_pre_call(hook_clone(&exec)).await;
        assert!(log.is_working("parent"));
        assert!(
            !log.is_working("child"),
            "activity is kept per top-level session"
        );
        log.on_post_call(exec).await;
        assert_eq!(log.activity().get("parent").map(|a| a.in_flight), Some(0));

        let write = hook(
            "child",
            "ct",
            call(
                "coder::create-file",
                json!({ "files": [{ "path": "gen.rs" }] }),
            ),
            &root_s,
            false,
        );
        log.on_pre_call(hook_clone(&write)).await;
        assert!(log.claimed_by_other(&file_s, "other"));
        assert!(!log.claimed_by_other(&file_s, "parent"));
        std::fs::write(&file, "fn main() {}\n").unwrap();
        log.on_post_call(write).await;
        assert!(log.claimed_by_other(&file_s, "other"));
        assert_eq!(log.load("parent").await.unwrap().turns[0].files.len(), 1);
    }

    fn hook_clone(input: &HookInput) -> HookInput {
        HookInput {
            metadata: input.metadata.clone(),
            call: input.call.clone(),
            session_id: input.session_id.clone(),
            turn_id: input.turn_id.clone(),
            result: None,
        }
    }
}
