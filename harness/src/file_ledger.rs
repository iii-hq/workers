//! The read ledger and `file-changed` (chat-ux W2.2): the harness notices
//! when a file the agent read changed since.
//!
//! - **Ledger.** Per session, in harness state, a scope of its own
//!   (`harness_read_ledger.<session_id>/ledger`: the state worker's file
//!   store rewrites a whole scope on each write, so a read rewrites only its
//!   session's ledger), not the transcript, so it survives compaction:
//!   `path → {mtime_ms, read_at_ms, entry_id}`, from successful
//!   `coder::read-file` results (the `mtime` of each entry). A subagent keeps
//!   its own. A ledger keeps its 200 most recently read paths and goes with
//!   its session; the 500 ledgers read most recently are kept (checked at the
//!   first write after the start and every 200th after it, read only once 50
//!   more ledger scopes exist than at the last pass). A pre-release build kept
//!   every ledger in one scope, `harness_read_ledger/<session_id>`: they move
//!   out at the start ([`migrate`]).
//! - **Writers.** Harness-wide, `harness_file_writers/<sha256(path)>` →
//!   `{session_id, at_ms, path}`, after every successful write call a session
//!   of this harness makes. The map keeps the 5,000 newest (by `at_ms`): the
//!   first write after the start, and every 200th after it, drops the rest.
//! - **The check.** At a turn's first step, and before a `coder::update-file`
//!   to a ledger path: one `coder::read-file` with `stat: true` per entry over
//!   the 50 newest ledger paths. A newer `mtime` is a change, unless this
//!   session or one of its subagents wrote it after the read (and the mtime
//!   is no later than that write).
//! - **On a change.** A custom `notice` (`reason` `file-changed`) for the app,
//!   the path stale in `context-items.files`, and a line for the model,
//!   sent as a `model_notice` of kind `file-changed` at the next step. The
//!   hook `on-post-file-change` is told of all changes of a check together.
//!   The ledger takes the new mtime, so one change tells once; reading the
//!   file again clears `stale`.
//!
//! The ide reports `mtime` in whole seconds: a change within the second of
//! the ledger's mtime goes unseen.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::call::ResultData;
use crate::clients::session::SessionClient;
use crate::context_items::files::{self, Action, ChangedBy, FileFunction, StalePaths, Touch};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::turn::TurnRecord;

/// A session's ledger is the scope `harness_read_ledger.<session_id>`
/// ([`ledger_scope`]), key [`LEDGER_KEY`].
pub const LEDGER_SCOPE_PREFIX: &str = "harness_read_ledger.";
pub const LEDGER_KEY: &str = "ledger";
/// Where a pre-release build kept every session's ledger, keyed by session id.
pub const LEGACY_LEDGER_SCOPE: &str = "harness_read_ledger";
pub const WRITERS_SCOPE: &str = "harness_file_writers";
/// The notice's `reason` and the model notice's `kind`.
pub const FILE_CHANGED: &str = "file-changed";
/// Paths one check stats.
pub const STAT_BATCH: usize = 50;
/// Paths a ledger keeps (the most recently read).
pub const LEDGER_FILES: usize = 200;
/// Ledgers kept (of the sessions that read most recently).
pub const LEDGERS_KEPT: usize = 500;
/// Ledger writes between two looks at how many ledgers there are.
const LEDGERS_PRUNE_EVERY: u64 = 200;
/// Ledger scopes past those of the last pass before the ledgers are read
/// again: a deleted ledger's empty scope stays listed until the state worker
/// restarts.
const LEDGERS_SLACK: usize = 50;
/// Ledgers read at once by a pass.
const LEDGERS_READ_AT_ONCE: usize = 8;
/// Writers the writers map keeps (the newest, by `at_ms`).
pub const WRITERS_KEPT: usize = 5_000;
/// Writes between two prunes of the writers map.
const WRITERS_PRUNE_EVERY: u64 = 200;
/// How far an mtime may run past this tree's own write and still be it.
const OWN_WRITE_SLACK_MS: i64 = 2_000;
const STAT_TIMEOUT_MS: u64 = 10_000;
/// Parents walked to tell whether a writer is one of this session's subagents.
const TREE_DEPTH: usize = 16;
const READ_FILE_ID: &str = "coder::read-file";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ledger {
    #[serde(default)]
    pub files: BTreeMap<String, LedgerEntry>,
    /// The turn whose first step ran the check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_turn_id: Option<String>,
    /// Lines for the model, sent at the next step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedgerEntry {
    /// The file's mtime when read (absent when the result did not carry it:
    /// the read time stands in).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime_ms: Option<i64>,
    pub read_at_ms: i64,
    pub entry_id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_by: Option<ChangedBy>,
}

impl LedgerEntry {
    fn baseline(&self) -> i64 {
        self.mtime_ms.unwrap_or(self.read_at_ms)
    }
}

/// The last session of this harness that wrote a path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Writer {
    pub session_id: String,
    pub at_ms: i64,
    #[serde(default)]
    pub path: String,
}

/// A file that changed since it was read.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub path: String,
    pub read_at_ms: i64,
    pub mtime_ms: i64,
    pub changed_by: Option<ChangedBy>,
}

// ── the ledger (pure) ──

impl Ledger {
    /// Take reads into the ledger: each path's mtime and time, not stale.
    pub fn record_reads(&mut self, reads: &[Touch], at_ms: i64, entry_id: &str) {
        for read in reads.iter().filter(|t| t.action == Action::Read) {
            self.files.insert(
                read.path.clone(),
                LedgerEntry {
                    mtime_ms: read.mtime_ms,
                    read_at_ms: at_ms,
                    entry_id: entry_id.to_string(),
                    stale: false,
                    changed_by: None,
                },
            );
        }
        if self.files.len() > LEDGER_FILES {
            let mut by_age: Vec<(i64, String)> = self
                .files
                .iter()
                .map(|(path, entry)| (entry.read_at_ms, path.clone()))
                .collect();
            by_age.sort();
            for (_, path) in by_age.into_iter().take(self.files.len() - LEDGER_FILES) {
                self.files.remove(&path);
            }
        }
    }

    /// The paths to stat: the [`STAT_BATCH`] most recently read, of `only`
    /// when given.
    pub fn stat_targets(&self, only: Option<&[String]>) -> Vec<String> {
        let mut paths: Vec<(&String, &LedgerEntry)> = self
            .files
            .iter()
            .filter(|(path, _)| only.is_none_or(|only| only.contains(path)))
            .collect();
        paths.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.read_at_ms));
        paths
            .into_iter()
            .take(STAT_BATCH)
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// Judge stat results (`path`, mtime in ms). A change takes the new
    /// mtime and marks the path stale; this tree's own write after the read
    /// takes the new mtime silently. `writers` holds the writer of each
    /// path that moved; `is_own` tells this session and its subagents.
    pub fn judge(
        &mut self,
        stats: &[(String, i64)],
        writers: &HashMap<String, Writer>,
        is_own: impl Fn(&str) -> bool,
    ) -> Vec<Change> {
        let mut out = Vec::new();
        for (path, mtime_ms) in stats {
            let Some(entry) = self.files.get_mut(path) else {
                continue;
            };
            if *mtime_ms <= entry.baseline() {
                continue;
            }
            let writer = writers
                .get(path)
                .filter(|writer| writer.at_ms >= entry.read_at_ms);
            if let Some(writer) = writer
                && is_own(&writer.session_id)
                && *mtime_ms <= writer.at_ms.saturating_add(OWN_WRITE_SLACK_MS)
            {
                entry.mtime_ms = Some(*mtime_ms);
                continue;
            }
            let changed_by = writer
                .filter(|writer| !is_own(&writer.session_id))
                .map(|writer| ChangedBy {
                    session_id: writer.session_id.clone(),
                    title: None,
                });
            entry.mtime_ms = Some(*mtime_ms);
            entry.stale = true;
            entry.changed_by = changed_by.clone();
            out.push(Change {
                path: path.clone(),
                read_at_ms: entry.read_at_ms,
                mtime_ms: *mtime_ms,
                changed_by,
            });
        }
        out
    }

    /// When it last took a read (0 when empty).
    pub fn newest_read_ms(&self) -> i64 {
        self.files
            .values()
            .map(|entry| entry.read_at_ms)
            .max()
            .unwrap_or(0)
    }

    pub fn stale_paths(&self) -> StalePaths {
        self.files
            .iter()
            .filter(|(_, entry)| entry.stale)
            .map(|(path, entry)| (path.clone(), entry.changed_by.clone()))
            .collect()
    }
}

/// The line the model reads.
pub fn model_line(path: &str, root: Option<&str>) -> String {
    let shown = files::relative(path, root).unwrap_or_else(|| path.to_string());
    format!("{shown} changed since you last read it; read it again before editing it.")
}

fn base_name(path: &str) -> &str {
    path.rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or(path)
}

/// The custom `notice` the app draws.
pub fn notice_data(change: &Change, root: Option<&str>) -> Value {
    let mut data = json!({
        "reason": FILE_CHANGED,
        "message": format!("{} changed since it was read", base_name(&change.path)),
        "tone": "info",
        "path": change.path,
        "read_at_ms": change.read_at_ms,
        "mtime_ms": change.mtime_ms,
    });
    if let Some(rel) = files::relative(&change.path, root) {
        data["rel_path"] = json!(rel);
    }
    if let Some(by) = &change.changed_by {
        data["changed_by"] = json!(by);
    }
    data
}

/// The paths (`path`, mtime in ms) of a stat answer: by position when it
/// answers every target, else by the path it reports.
pub fn stat_results(targets: &[String], answer: &Value) -> Vec<(String, i64)> {
    let Some(rows) = answer.get("results").and_then(Value::as_array) else {
        return Vec::new();
    };
    let aligned = rows.len() == targets.len();
    rows.iter()
        .enumerate()
        .filter(|(_, row)| row.get("success").and_then(Value::as_bool) != Some(false))
        .filter_map(|(index, row)| {
            let mtime = row
                .get("mtime")
                .and_then(Value::as_i64)?
                .saturating_mul(1000);
            let path = if aligned {
                targets[index].clone()
            } else {
                row.get("path").and_then(Value::as_str)?.to_string()
            };
            Some((path, mtime))
        })
        .collect()
}

fn writer_key(path: &str) -> String {
    format!("{:x}", Sha256::digest(path.as_bytes()))
}

/// The writers past the newest `kept` (by `at_ms`), to drop.
pub fn writers_past(mut writers: Vec<Writer>, kept: usize) -> Vec<Writer> {
    if writers.len() <= kept {
        return Vec::new();
    }
    writers.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| a.path.cmp(&b.path)));
    writers.split_off(kept)
}

/// Whether this write prunes the writers map: the first after the start,
/// then every [`WRITERS_PRUNE_EVERY`]th.
fn prune_due() -> bool {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    WRITES
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        .is_multiple_of(WRITERS_PRUNE_EVERY)
}

/// Whether this ledger write looks at how many ledgers there are: the first
/// after the start, then every [`LEDGERS_PRUNE_EVERY`]th.
fn ledger_prune_due() -> bool {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    WRITES
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        .is_multiple_of(LEDGERS_PRUNE_EVERY)
}

/// A session's ledger scope.
pub fn ledger_scope(session_id: &str) -> String {
    format!("{LEDGER_SCOPE_PREFIX}{session_id}")
}

/// Whether `scopes` ledger scopes call for a pass, `last` there at the last
/// one (0 before the first): past [`LEDGERS_KEPT`], and [`LEDGERS_SLACK`]
/// more than then, or fewer (the state worker restarted and forgot the
/// empty scopes).
pub fn ledger_pass_due(scopes: usize, last: usize) -> bool {
    scopes > LEDGERS_KEPT && (scopes < last || scopes >= last + LEDGERS_SLACK)
}

/// The sessions whose ledgers go, of `ledgers` (`session id`, newest read):
/// past the `kept` read most recently.
pub fn ledgers_past(mut ledgers: Vec<(String, i64)>, kept: usize) -> Vec<String> {
    if ledgers.len() <= kept {
        return Vec::new();
    }
    ledgers.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ledgers
        .split_off(kept)
        .into_iter()
        .map(|(session_id, _)| session_id)
        .collect()
}

/// Drop the ledgers past the [`LEDGERS_KEPT`] read most recently. Best
/// effort; the ledgers are read only when a pass is due ([`ledger_pass_due`]).
async fn prune_ledgers(deps: &Deps, timeout: u64) {
    static LAST_PASS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let scopes: Vec<String> = match crate::state::list_groups(&deps.iii, timeout).await {
        Ok(groups) => groups
            .into_iter()
            .filter(|group| group.starts_with(LEDGER_SCOPE_PREFIX))
            .collect(),
        Err(error) => {
            tracing::debug!(%error, "could not list the read ledgers");
            return;
        }
    };
    let last = LAST_PASS.load(std::sync::atomic::Ordering::Relaxed);
    if !ledger_pass_due(scopes.len(), last) {
        return;
    }
    LAST_PASS.store(scopes.len(), std::sync::atomic::Ordering::Relaxed);
    drop_ledgers_past(deps, scopes, timeout).await;
}

/// Read the ledgers of `scopes` and drop those past the [`LEDGERS_KEPT`]
/// read most recently.
async fn drop_ledgers_past(deps: &Deps, scopes: Vec<String>, timeout: u64) {
    use futures_util::stream::{self, StreamExt};

    let ledgers: Vec<(String, i64)> = stream::iter(scopes)
        .map(|scope| async move {
            let value = crate::state::state_get(&deps.iii, &scope, LEDGER_KEY, timeout).await;
            let session_id = scope.strip_prefix(LEDGER_SCOPE_PREFIX)?.to_string();
            match value {
                Ok(Value::Null) | Err(_) => None,
                Ok(value) => Some((
                    session_id,
                    serde_json::from_value::<Ledger>(value)
                        .map(|ledger| ledger.newest_read_ms())
                        .unwrap_or(0),
                )),
            }
        })
        .buffer_unordered(LEDGERS_READ_AT_ONCE)
        .filter_map(std::future::ready)
        .collect()
        .await;
    for session_id in ledgers_past(ledgers, LEDGERS_KEPT) {
        let _guard = guard(deps, &session_id).await;
        if let Err(error) =
            crate::state::state_delete(&deps.iii, &ledger_scope(&session_id), LEDGER_KEY, timeout)
                .await
        {
            tracing::debug!(%error, "could not drop an old read ledger");
            return;
        }
    }
}

/// Drop the writers past the newest [`WRITERS_KEPT`]. Best effort.
async fn prune_writers(deps: &Deps, timeout: u64) {
    let listed = match crate::state::state_list(&deps.iii, WRITERS_SCOPE, timeout).await {
        Ok(listed) => listed,
        Err(error) => {
            tracing::debug!(%error, "could not list the file writers");
            return;
        }
    };
    let writers: Vec<Writer> = crate::state::parse_list(&listed);
    for writer in writers_past(writers, WRITERS_KEPT) {
        let key = writer_key(&writer.path);
        if let Err(error) =
            crate::state::state_delete(&deps.iii, WRITERS_SCOPE, &key, timeout).await
        {
            tracing::debug!(%error, "could not drop an old file writer");
            return;
        }
    }
}

fn notice_entry_id(turn_id: &str, change: &Change) -> String {
    let seed = format!("{}\n{}", change.path, change.mtime_ms);
    let hash = format!("{:x}", Sha256::digest(seed.as_bytes()));
    format!("e_{turn_id}_file_changed_{}", &hash[..16])
}

// ── state ──

async fn timeout(deps: &Deps) -> u64 {
    deps.cfg().await.session_timeout_ms
}

/// Whether the pre-release scope is known empty ([`migrate`] emptied it):
/// until then a session without a ledger of its own is looked up there.
static LEGACY_GONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn legacy_gone() -> bool {
    LEGACY_GONE.load(std::sync::atomic::Ordering::Relaxed)
}

/// A ledger in state: `None` when there is none.
async fn read_ledger(
    deps: &Deps,
    scope: &str,
    key: &str,
    session_id: &str,
    timeout: u64,
) -> Result<Option<Ledger>, HarnessError> {
    let value = crate::state::state_get(&deps.iii, scope, key, timeout).await?;
    if value.is_null() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_value(value).unwrap_or_else(
        |error| {
            tracing::warn!(session_id, %error, "unreadable read ledger; starting over");
            Ledger::default()
        },
    )))
}

/// A session's ledger (empty when it has none); `Err` when state could not
/// be read.
async fn try_load(deps: &Deps, session_id: &str) -> Result<Ledger, HarnessError> {
    let timeout = timeout(deps).await;
    let scope = ledger_scope(session_id);
    if let Some(ledger) = read_ledger(deps, &scope, LEDGER_KEY, session_id, timeout).await? {
        return Ok(ledger);
    }
    if legacy_gone() {
        return Ok(Ledger::default());
    }
    Ok(
        read_ledger(deps, LEGACY_LEDGER_SCOPE, session_id, session_id, timeout)
            .await?
            .unwrap_or_default(),
    )
}

pub async fn load(deps: &Deps, session_id: &str) -> Ledger {
    try_load(deps, session_id).await.unwrap_or_else(|error| {
        tracing::debug!(session_id, %error, "could not read the read ledger");
        Ledger::default()
    })
}

/// Write a session's ledger (the caller holds its lock); now and then the
/// ledgers are pruned ([`prune_ledgers`]) after it.
async fn save(deps: &Deps, session_id: &str, ledger: &Ledger) {
    let timeout = timeout(deps).await;
    let Ok(value) = serde_json::to_value(ledger) else {
        return;
    };
    let scope = ledger_scope(session_id);
    if let Err(error) = crate::state::state_set(&deps.iii, &scope, LEDGER_KEY, value, timeout).await
    {
        tracing::warn!(session_id, %error, "could not write the read ledger");
        return;
    }
    if ledger_prune_due() {
        let deps = deps.clone();
        tokio::spawn(async move { prune_ledgers(&deps, timeout).await });
    }
}

/// A deleted session's ledger goes with it.
pub async fn forget(deps: &Deps, session_id: &str, timeout: u64) -> Result<(), HarnessError> {
    let _guard = guard(deps, session_id).await;
    let scope = ledger_scope(session_id);
    crate::state::state_delete(&deps.iii, &scope, LEDGER_KEY, timeout).await?;
    if !legacy_gone() {
        crate::state::state_delete(&deps.iii, LEGACY_LEDGER_SCOPE, session_id, timeout).await?;
    }
    Ok(())
}

/// Move the ledgers a pre-release build kept in one scope
/// ([`LEGACY_LEDGER_SCOPE`]) to their own, once, at the start: each is
/// read, written to its session's scope unless one is there already, and
/// deleted. Until it is done, [`load`] looks a ledger up there too.
pub async fn migrate(deps: &Deps) {
    let timeout = timeout(deps).await;
    let keys = match crate::state::list_keys(&deps.iii, LEGACY_LEDGER_SCOPE, timeout).await {
        Ok(keys) => keys,
        Err(error) => {
            tracing::debug!(%error, "could not list the pre-release read ledgers");
            return;
        }
    };
    let mut moved = 0usize;
    for session_id in &keys {
        let _guard = guard(deps, session_id).await;
        let scope = ledger_scope(session_id);
        let outcome = async {
            if crate::state::state_get(&deps.iii, &scope, LEDGER_KEY, timeout)
                .await?
                .is_null()
            {
                let old =
                    crate::state::state_get(&deps.iii, LEGACY_LEDGER_SCOPE, session_id, timeout)
                        .await?;
                if !old.is_null() {
                    crate::state::state_set(&deps.iii, &scope, LEDGER_KEY, old, timeout).await?;
                    moved += 1;
                }
            }
            crate::state::state_delete(&deps.iii, LEGACY_LEDGER_SCOPE, session_id, timeout).await
        }
        .await;
        if let Err(error) = outcome {
            tracing::warn!(session_id, %error, "could not move a pre-release read ledger");
            return;
        }
    }
    LEGACY_GONE.store(true, std::sync::atomic::Ordering::Relaxed);
    if !keys.is_empty() {
        tracing::info!(moved, "read ledgers moved to a scope per session");
    }
}

async fn guard(deps: &Deps, session_id: &str) -> crate::locks::LockGuard {
    deps.locks.guard(&format!("read_ledger:{session_id}")).await
}

/// The stale paths of `session_id`'s ledger, for `context-items.files`;
/// `None` when state could not be read.
pub async fn stale_paths(deps: &Deps, session_id: &str) -> Option<StalePaths> {
    match try_load(deps, session_id).await {
        Ok(ledger) => Some(ledger.stale_paths()),
        Err(error) => {
            tracing::debug!(session_id, %error, "could not read the read ledger");
            None
        }
    }
}

/// After a call's result is in the transcript: its reads into the session's
/// ledger, its writes into the writers map. Best effort.
pub async fn record_result(
    deps: &Deps,
    session_id: &str,
    function_id: &str,
    arguments: &Value,
    data: &ResultData,
    entry_id: &str,
    root: Option<&str>,
) {
    let Some(function) = files::file_function(function_id) else {
        return;
    };
    let from_args = files::arg_touches(function, arguments);
    let touches: Vec<Touch> = files::touches(function, &from_args, &data.details, data.is_error)
        .into_iter()
        .map(|mut touch| {
            touch.path = files::absolute(&touch.path, root);
            touch.from = touch.from.map(|from| files::absolute(&from, root));
            touch
        })
        .collect();
    if touches.is_empty() {
        return;
    }
    let now = crate::types::message::AgentMessage::now_ms();
    if function == FileFunction::Read {
        let _guard = guard(deps, session_id).await;
        let mut ledger = load(deps, session_id).await;
        ledger.record_reads(&touches, now, entry_id);
        save(deps, session_id, &ledger).await;
        return;
    }
    let timeout = timeout(deps).await;
    let mut paths: Vec<String> = Vec::new();
    for touch in touches.into_iter().filter(|touch| touch.action.writes()) {
        paths.push(touch.path);
        paths.extend(touch.from);
    }
    for path in paths {
        let writer = Writer {
            session_id: session_id.to_string(),
            at_ms: now,
            path: path.clone(),
        };
        let Ok(value) = serde_json::to_value(&writer) else {
            continue;
        };
        if let Err(error) =
            crate::state::state_set(&deps.iii, WRITERS_SCOPE, &writer_key(&path), value, timeout)
                .await
        {
            tracing::debug!(session_id, path = %path, %error, "could not record a file writer");
        }
    }
    if prune_due() {
        prune_writers(deps, timeout).await;
    }
}

/// Whether `writer` is `session_id` or one of its subagents.
async fn in_tree(session: &SessionClient, session_id: &str, writer: &str) -> bool {
    let mut current = writer.to_string();
    for _ in 0..TREE_DEPTH {
        if current == session_id {
            return true;
        }
        let Ok(Some(summary)) = session.summary(&current).await else {
            return false;
        };
        match summary.meta_str("parent_session_id") {
            Some(parent) => current = parent.to_string(),
            None => return false,
        }
    }
    false
}

/// Stat `targets` through the ide, scoped as the session's calls are.
async fn stat(deps: &Deps, record: &TurnRecord, targets: &[String]) -> Vec<(String, i64)> {
    if targets.is_empty() || deps.function_known_absent(READ_FILE_ID).await {
        return Vec::new();
    }
    let timeout = timeout(deps).await;
    let grants = crate::filesystem_grants::roots(&deps.iii, &record.session_id, timeout)
        .await
        .unwrap_or_default();
    let payload = json!({
        "paths": targets.iter().map(|path| json!({ "path": path, "stat": true })).collect::<Vec<_>>(),
    });
    let payload = crate::filesystem_scope::inject(
        READ_FILE_ID,
        payload,
        record.options.filesystem_root(),
        &grants,
        deps.filesystem_boundary(READ_FILE_ID, Some(&record.options))
            .await,
    );
    let request = iii_sdk::protocol::CallRequest {
        function_id: READ_FILE_ID.into(),
        payload,
        action: None,
        timeout_ms: Some(STAT_TIMEOUT_MS),
    };
    match deps.iii.call(request).await {
        Ok(out) => {
            let out = out.get("value").cloned().unwrap_or(out);
            stat_results(targets, &out)
        }
        Err(error) => {
            tracing::debug!(session_id = %record.session_id, %error, "could not stat the read files");
            Vec::new()
        }
    }
}

/// Check `ledger`'s paths (of `only`, when given): stat them, judge, tell
/// the app and the hook, and queue the model's lines. The caller holds the
/// ledger's lock and saves it.
async fn check(
    deps: &Deps,
    session: &SessionClient,
    record: &TurnRecord,
    ledger: &mut Ledger,
    only: Option<&[String]>,
) {
    let targets = ledger.stat_targets(only);
    let stats = stat(deps, record, &targets).await;
    // Writers only for the paths that moved.
    let timeout = timeout(deps).await;
    let mut writers = HashMap::new();
    for (path, mtime) in &stats {
        let Some(entry) = ledger.files.get(path) else {
            continue;
        };
        if *mtime <= entry.baseline() {
            continue;
        }
        if let Ok(value) =
            crate::state::state_get(&deps.iii, WRITERS_SCOPE, &writer_key(path), timeout).await
            && let Ok(writer) = serde_json::from_value::<Writer>(value)
        {
            writers.insert(path.clone(), writer);
        }
    }
    let mut own = HashMap::new();
    for writer in writers.values() {
        if !own.contains_key(&writer.session_id) {
            let mine = in_tree(session, &record.session_id, &writer.session_id).await;
            own.insert(writer.session_id.clone(), mine);
        }
    }
    let mut changes = ledger.judge(&stats, &writers, |id| {
        id == record.session_id || own.get(id).copied().unwrap_or(false)
    });
    if changes.is_empty() {
        return;
    }
    let mut titles: HashMap<String, Option<String>> = HashMap::new();
    for change in &mut changes {
        let Some(by) = change.changed_by.as_mut() else {
            continue;
        };
        if !titles.contains_key(&by.session_id) {
            let title = session
                .summary(&by.session_id)
                .await
                .ok()
                .flatten()
                .map(|s| s.title)
                .filter(|t| !t.trim().is_empty());
            titles.insert(by.session_id.clone(), title);
        }
        by.title = titles.get(&by.session_id).cloned().flatten();
        if let Some(entry) = ledger.files.get_mut(&change.path) {
            entry.changed_by = Some(by.clone());
        }
    }
    let root = record.options.filesystem_root();
    for change in &changes {
        if let Err(error) = session
            .append_custom(
                &record.session_id,
                "notice",
                notice_data(change, root),
                &notice_entry_id(&record.turn_id, change),
                Some(&json!({ "turn_id": record.turn_id })),
            )
            .await
        {
            tracing::warn!(session_id = %record.session_id, %error, "could not append a file-changed notice");
        }
        let line = model_line(&change.path, root);
        if !ledger.pending.contains(&line) {
            ledger.pending.push(line);
        }
    }
    deps.hooks.tell_post_file_change(record, &changes);
    tracing::info!(
        session_id = %record.session_id,
        turn_id = %record.turn_id,
        changed = changes.len(),
        "files changed since the agent read them"
    );
}

/// The `file-changed` text for this step's notices: at a turn's first step
/// the ledger is checked first. `None` when nothing changed.
pub async fn step_notice(
    deps: &Deps,
    session: &SessionClient,
    record: &TurnRecord,
    step: u64,
) -> Option<String> {
    let _guard = guard(deps, &record.session_id).await;
    let mut ledger = load(deps, &record.session_id).await;
    if ledger.files.is_empty() && ledger.pending.is_empty() {
        return None;
    }
    if step == 0 && ledger.checked_turn_id.as_deref() != Some(record.turn_id.as_str()) {
        check(deps, session, record, &mut ledger, None).await;
        ledger.checked_turn_id = Some(record.turn_id.clone());
        save(deps, &record.session_id, &ledger).await;
    }
    (!ledger.pending.is_empty()).then(|| ledger.pending.join("\n"))
}

/// The model was told: drop the queued lines.
pub async fn clear_pending(deps: &Deps, session_id: &str) {
    let _guard = guard(deps, session_id).await;
    let mut ledger = load(deps, session_id).await;
    if !ledger.pending.is_empty() {
        ledger.pending.clear();
        save(deps, session_id, &ledger).await;
    }
}

/// Before a `coder::update-file` is dispatched: check the ledger paths it
/// edits. A change is told to the model at the next step.
pub async fn check_before_edit(
    deps: &Deps,
    session: &SessionClient,
    record: &TurnRecord,
    arguments: &Value,
) {
    let root = record.options.filesystem_root();
    let paths: Vec<String> = files::arg_touches(FileFunction::Update, arguments)
        .into_iter()
        .map(|touch| files::absolute(&touch.path, root))
        .collect();
    if paths.is_empty() {
        return;
    }
    let _guard = guard(deps, &record.session_id).await;
    let mut ledger = load(deps, &record.session_id).await;
    let only: Vec<String> = paths
        .into_iter()
        .filter(|path| ledger.files.contains_key(path))
        .collect();
    if only.is_empty() {
        return;
    }
    let before = ledger.clone();
    check(deps, session, record, &mut ledger, Some(&only)).await;
    if ledger != before {
        save(deps, &record.session_id, &ledger).await;
    }
}

#[cfg(test)]
mod tests;
