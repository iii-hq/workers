//! `database::saveQuery` / `listSavedQueries` / `deleteSavedQuery` /
//! `history` — the queries you keep, and the ones you ran.
//!
//! These are thin wrappers over the `state` worker, not a store of their own.
//! Query history used to live in browser `localStorage`, which meant it
//! existed for one person, in one browser, and vanished on a cache clear. On
//! `state::*` it survives restarts, any agent can read it, and an agent can
//! save a query for a human to find in the console.
//!
//! Recording is deliberately cheap and deliberately lossy: it is fire and
//! forget, the query path only queues the entry, and a `state` failure never
//! fails the user's query. One write at a time per database, with a short
//! pause after each: queries that run meanwhile wait in memory and go out
//! together. Every write re-stores the capped tail of the list
//! (`history_max_entries` / `history_max_bytes`) — an unbounded value grows
//! until the `state` worker can no longer serve it over its engine
//! connection, which takes `state::*` down for everyone. History is a
//! convenience, not an audit log. It is off by default (`history_max_entries`
//! is `0`) because recording costs a `state::get` and a
//! `state::set`, often more than the query itself; set it above `0` to turn
//! it on — for an audit trail, observe
//! `database::on-row-changed` instead.

use super::query::err_to_str;
use crate::config::WorkerConfig;
use crate::error::DbError;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

/// Scope every key lives under in the `state` worker.
pub(super) const SCOPE: &str = "database";
/// Entries returned by `history` unless the caller asks otherwise.
const HISTORY_LIMIT: usize = 50;
/// SQL longer than this is truncated before it is stored.
const MAX_SQL_CHARS: usize = 4_000;

fn saved_key(db: &str) -> String {
    format!("saved:{db}")
}

fn history_key(db: &str) -> String {
    format!("history:{db}")
}

pub(super) async fn call(
    iii: &Arc<IIIClient>,
    function_id: &str,
    payload: Value,
) -> Result<Value, String> {
    iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
    .map_err(|e| {
        err_to_str(DbError::ConfigError {
            message: format!(
                "{function_id} failed: {e}. Saved queries and history need the `state` \
                 worker — run `iii call compose::add worker=state`."
            ),
        })
    })
}

async fn state_get(iii: &Arc<IIIClient>, key: &str) -> Result<Vec<Value>, String> {
    let raw = call(iii, "state::get", json!({"scope": SCOPE, "key": key})).await?;
    // A missing key is an empty list, not an error.
    Ok(raw
        .get("value")
        .or(Some(&raw))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

async fn state_set(iii: &Arc<IIIClient>, key: &str, value: Value) -> Result<(), String> {
    call(
        iii,
        "state::set",
        json!({"scope": SCOPE, "key": key, "value": value}),
    )
    .await?;
    Ok(())
}

/* ---------------- saved queries ---------------- */

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SavedQuery {
    pub id: String,
    pub name: String,
    pub sql: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub saved_at: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SaveQueryReq {
    #[serde(default)]
    pub db: Option<String>,
    pub name: String,
    pub sql: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SaveQueryResp {
    pub id: String,
    pub replaced: bool,
}

pub async fn save(
    iii: &Arc<IIIClient>,
    db: &str,
    req: SaveQueryReq,
) -> Result<SaveQueryResp, String> {
    if req.name.trim().is_empty() || req.sql.trim().is_empty() {
        return Err(err_to_str(DbError::InvalidParam {
            index: 0,
            reason: "name and sql are both required".into(),
        }));
    }
    let key = saved_key(db);
    let mut items: Vec<SavedQuery> = state_get(iii, &key)
        .await?
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect();

    // Saving under an existing name replaces it rather than accumulating
    // near-duplicates the user then has to tell apart.
    let replaced = items.iter().any(|q| q.name == req.name);
    let id = items
        .iter()
        .find(|q| q.name == req.name)
        .map(|q| q.id.clone())
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    items.retain(|q| q.name != req.name);
    items.push(SavedQuery {
        id: id.clone(),
        name: req.name,
        sql: truncate(&req.sql),
        description: req.description,
        saved_at: now(),
    });
    items.sort_by(|a, b| a.name.cmp(&b.name));

    state_set(iii, &key, serde_json::to_value(&items).unwrap_or(json!([]))).await?;
    Ok(SaveQueryResp { id, replaced })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListSavedReq {
    #[serde(default)]
    pub db: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListSavedResp {
    pub queries: Vec<SavedQuery>,
    pub count: usize,
}

pub async fn list(iii: &Arc<IIIClient>, db: &str) -> Result<ListSavedResp, String> {
    let queries: Vec<SavedQuery> = state_get(iii, &saved_key(db))
        .await?
        .into_iter()
        // Drop anything that no longer parses rather than failing the call —
        // a stale entry should not make the list unreadable.
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect();
    Ok(ListSavedResp {
        count: queries.len(),
        queries,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteSavedReq {
    #[serde(default)]
    pub db: Option<String>,
    /// Either the id returned by `saveQuery`, or the name it was saved under.
    pub id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteSavedResp {
    pub deleted: bool,
}

pub async fn delete(
    iii: &Arc<IIIClient>,
    db: &str,
    req: DeleteSavedReq,
) -> Result<DeleteSavedResp, String> {
    let key = saved_key(db);
    let mut items: Vec<SavedQuery> = state_get(iii, &key)
        .await?
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect();
    let before = items.len();
    items.retain(|q| q.id != req.id && q.name != req.id);
    let deleted = items.len() != before;
    if deleted {
        state_set(iii, &key, serde_json::to_value(&items).unwrap_or(json!([]))).await?;
    }
    Ok(DeleteSavedResp { deleted })
}

/* ---------------- history ---------------- */

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HistoryEntry {
    pub sql: String,
    pub verb: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_count: Option<usize>,
    pub at: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct HistoryReq {
    #[serde(default)]
    pub db: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HistoryResp {
    pub entries: Vec<HistoryEntry>,
    pub count: usize,
}

pub async fn history(
    iii: &Arc<IIIClient>,
    db: &str,
    req: HistoryReq,
) -> Result<HistoryResp, String> {
    let raw = state_get(iii, &history_key(db)).await?;
    let all: Vec<HistoryEntry> = raw
        .iter()
        .filter_map(|v| serde_json::from_value(v.clone()).ok())
        .collect();

    // The stored list is capped on write, so `take` self-bounds.
    let limit = req.limit.unwrap_or(HISTORY_LIMIT).max(1);
    let entries: Vec<HistoryEntry> = all.into_iter().rev().take(limit).collect();
    Ok(HistoryResp {
        count: entries.len(),
        entries,
    })
}

/// Databases whose stored history could not be read. Their next write skips
/// the read and replaces the value wholesale: merely serving an oversized
/// value can reset the `state` worker's connection, so recovery must never
/// depend on reading the value it is recovering from.
static RESET_PENDING: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

fn reset_pending(db: &str) -> bool {
    RESET_PENDING.lock().is_ok_and(|s| s.contains(db))
}

fn mark_reset_pending(db: &str) {
    if let Ok(mut s) = RESET_PENDING.lock() {
        s.insert(db.to_string());
    }
}

fn clear_reset_pending(db: &str) {
    if let Ok(mut s) = RESET_PENDING.lock() {
        s.remove(db);
    }
}

/// Entries waiting to be written, per database. A database has a key here
/// exactly while its one writer task runs.
static PENDING: LazyLock<Mutex<HashMap<String, VecDeque<HistoryEntry>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Pause after each write: under steady load the queue is never empty, and
/// writes would otherwise run back to back.
const WRITE_GAP: Duration = Duration::from_millis(100);

/// Queue an entry, dropping the oldest past the cap. `true` when the database
/// has no writer, so the caller must start one.
fn enqueue(db: &str, entry: HistoryEntry, max_entries: usize) -> bool {
    let Ok(mut pending) = PENDING.lock() else {
        return false;
    };
    let idle = !pending.contains_key(db);
    let queue = pending.entry(db.to_string()).or_default();
    queue.push_back(entry);
    while queue.len() > max_entries {
        queue.pop_front();
    }
    idle
}

/// What the writer stores next. `None` ends the writer: nothing waits.
fn next_batch(db: &str) -> Option<VecDeque<HistoryEntry>> {
    let mut pending = PENDING.lock().ok()?;
    let batch = std::mem::take(pending.get_mut(db)?);
    if batch.is_empty() {
        pending.remove(db);
        return None;
    }
    Some(batch)
}

/// At most one line per interval: a `state` outage fails on every write.
const WARN_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Default)]
struct WarnLimit {
    last: Option<Instant>,
    count: u64,
}

impl WarnLimit {
    /// Counts `n` more. When a line may be logged, what it stands for: these
    /// and the ones left out since the last line.
    fn admit(&mut self, now: Instant, n: u64) -> Option<u64> {
        self.count += n;
        if self.last.is_some_and(|last| now - last < WARN_INTERVAL) {
            return None;
        }
        self.last = Some(now);
        Some(std::mem::take(&mut self.count))
    }
}

static UNREADABLE: LazyLock<Mutex<WarnLimit>> = LazyLock::new(Default::default);
static NOT_RECORDED: LazyLock<Mutex<WarnLimit>> = LazyLock::new(Default::default);

fn admitted(limit: &Mutex<WarnLimit>, n: usize) -> Option<u64> {
    let mut limit = limit.lock().ok()?;
    limit.admit(Instant::now(), n as u64)
}

/// Record one run, when history is on. Fire and forget: the query path only
/// queues the entry, and a failure is logged rather than surfaced, because
/// losing a history line must never fail the query the user actually asked for.
pub async fn record(
    iii: &Arc<IIIClient>,
    config: &Arc<RwLock<WorkerConfig>>,
    db: String,
    sql: &str,
    duration_ms: u64,
    row_count: usize,
) {
    let max_entries = {
        let cfg = config.read().await;
        if !cfg.records_history() {
            return;
        }
        cfg.history_max_entries
    };
    let entry = HistoryEntry {
        sql: truncate(sql),
        verb: leading_verb(sql),
        duration_ms: Some(duration_ms),
        row_count: Some(row_count),
        at: now(),
    };
    if enqueue(&db, entry, max_entries) {
        let (iii, config) = (iii.clone(), config.clone());
        tokio::spawn(async move {
            while let Some(batch) = next_batch(&db) {
                write_batch(&iii, &config, &db, batch).await;
                tokio::time::sleep(WRITE_GAP).await;
            }
        });
    }
}

/// Each write stores the capped tail of the list: read, append, trim to the
/// configured caps, replace. A batch whose write fails is dropped, which the
/// lossy-by-design charter above allows. A stored value that cannot be read
/// (missing worker, or a pre-cap oversized blob) is replaced instead of
/// retried, losing old lines but unwedging `state`.
async fn write_batch(
    iii: &Arc<IIIClient>,
    config: &RwLock<WorkerConfig>,
    db: &str,
    batch: VecDeque<HistoryEntry>,
) {
    let (max_entries, max_bytes) = {
        let cfg = config.read().await;
        if !cfg.records_history() {
            return;
        }
        (cfg.history_max_entries, cfg.history_max_bytes)
    };
    let key = history_key(db);
    let mut items = if reset_pending(db) {
        Vec::new()
    } else {
        match state_get(iii, &key).await {
            Ok(items) => items,
            Err(e) => {
                mark_reset_pending(db);
                if let Some(times) = admitted(&UNREADABLE, 1) {
                    tracing::warn!(error = %e, times, "history unreadable; next write resets it");
                }
                Vec::new()
            }
        }
    };
    items.extend(
        batch
            .iter()
            .map(|entry| serde_json::to_value(entry).unwrap_or(json!({}))),
    );
    trim_to_caps(&mut items, max_entries, max_bytes);
    match state_set(iii, &key, Value::Array(items)).await {
        Ok(()) => clear_reset_pending(db),
        Err(e) => {
            if let Some(entries) = admitted(&NOT_RECORDED, batch.len()) {
                tracing::warn!(error = %e, entries, "history not recorded");
            }
        }
    }
}

/// Drop oldest entries until the list fits both caps.
///
/// Byte size is the compact `serde_json` encoding, computed without
/// re-serializing the list per drop: `[]` is 2 bytes, `n` entries cost the
/// 2 brackets plus their summed lengths plus `n − 1` commas.
fn trim_to_caps(entries: &mut Vec<Value>, max_entries: usize, max_bytes: usize) {
    let lens: Vec<usize> = entries
        .iter()
        .map(|v| serde_json::to_vec(v).map_or(usize::MAX, |b| b.len()))
        .collect();
    let mut kept = 0usize;
    let mut bytes = 0usize;
    for len in lens.iter().rev() {
        let with_next = bytes
            .saturating_add(*len)
            .saturating_add(2) // brackets
            .saturating_add(kept); // commas once this entry joins
        if kept == max_entries || with_next > max_bytes {
            break;
        }
        bytes += len;
        kept += 1;
    }
    let surplus = entries.len() - kept;
    entries.drain(..surplus);
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn truncate(sql: &str) -> String {
    if sql.chars().count() <= MAX_SQL_CHARS {
        return sql.to_string();
    }
    let head: String = sql.chars().take(MAX_SQL_CHARS).collect();
    format!("{head}…")
}

/// First keyword, lowercased — enough to group history without storing a
/// parse tree.
fn leading_verb(sql: &str) -> String {
    sql.split(|c: char| !c.is_ascii_alphabetic())
        .find(|w| !w.is_empty())
        .unwrap_or("unknown")
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PoolConfig;
    use crate::handlers::{AppState, query};
    use crate::pool::{Pool, SqlitePool};
    use crate::row_changes::RowChangeBus;

    #[test]
    fn leading_verb_ignores_punctuation_and_case() {
        assert_eq!(leading_verb("  SELECT * FROM t"), "select");
        assert_eq!(leading_verb("(select 1)"), "select");
        assert_eq!(leading_verb("INSERT INTO t VALUES (1)"), "insert");
        assert_eq!(leading_verb(""), "unknown");
    }

    #[test]
    fn long_sql_is_truncated_with_a_marker() {
        let long = "x".repeat(MAX_SQL_CHARS + 50);
        let t = truncate(&long);
        assert_eq!(t.chars().count(), MAX_SQL_CHARS + 1);
        assert!(t.ends_with('…'));

        let short = "SELECT 1";
        assert_eq!(truncate(short), short);
    }

    #[test]
    fn truncation_counts_characters_not_bytes() {
        // A byte-based cut would slice a multi-byte character in half.
        let s = "é".repeat(MAX_SQL_CHARS + 10);
        let t = truncate(&s);
        assert_eq!(t.chars().count(), MAX_SQL_CHARS + 1);
    }

    #[test]
    fn keys_are_scoped_per_database() {
        assert_eq!(saved_key("primary"), "saved:primary");
        assert_eq!(history_key("analytics"), "history:analytics");
    }

    fn entry(sql: &str) -> Value {
        serde_json::to_value(HistoryEntry {
            sql: sql.into(),
            verb: leading_verb(sql),
            duration_ms: Some(12),
            row_count: Some(3),
            at: "2026-08-06T00:00:00+00:00".into(),
        })
        .unwrap()
    }

    #[test]
    fn trim_keeps_newest_within_entry_cap() {
        let mut items: Vec<Value> = (0..5).map(|i| entry(&format!("select {i}"))).collect();
        trim_to_caps(&mut items, 3, usize::MAX);
        let sqls: Vec<&str> = items.iter().map(|v| v["sql"].as_str().unwrap()).collect();
        assert_eq!(sqls, ["select 2", "select 3", "select 4"]);
    }

    #[test]
    fn trim_enforces_byte_cap_dropping_oldest() {
        let mut items: Vec<Value> = (0..10).map(|i| entry(&format!("select {i}"))).collect();
        // One byte short of fitting all ten forces at least one drop.
        let cap = serde_json::to_vec(&Value::Array(items.clone()))
            .unwrap()
            .len()
            - 1;
        trim_to_caps(&mut items, usize::MAX, cap);
        assert!(!items.is_empty() && items.len() < 10);
        assert_eq!(items.last().unwrap()["sql"], "select 9");
        assert!(serde_json::to_vec(&Value::Array(items)).unwrap().len() <= cap);
    }

    #[test]
    fn trim_byte_accounting_matches_serde_exactly() {
        // The trim never re-serializes the whole list, so its arithmetic must
        // match serde's compact encoding to the byte — including multi-byte
        // and escaped content.
        let items = vec![
            entry("select 'plain'"),
            entry("select 'héllo … ↹'"),
            entry("select \"quoted\\backslash\"\n\t"),
        ];
        let summed: usize = items
            .iter()
            .map(|v| serde_json::to_vec(v).unwrap().len())
            .sum();
        let actual = serde_json::to_vec(&Value::Array(items.clone()))
            .unwrap()
            .len();
        assert_eq!(2 + summed + (items.len() - 1), actual);
        assert_eq!(serde_json::to_vec(&Value::Array(vec![])).unwrap().len(), 2);
    }

    #[test]
    fn oversized_single_entry_yields_empty_history() {
        let mut items = vec![entry(&"x".repeat(1_000))];
        trim_to_caps(&mut items, 10, 64);
        assert!(items.is_empty());
    }

    #[test]
    fn trim_noop_when_within_caps() {
        let mut items: Vec<Value> = (0..3).map(|i| entry(&format!("select {i}"))).collect();
        let before = items.clone();
        trim_to_caps(&mut items, 200, 262_144);
        assert_eq!(items, before);
    }

    #[test]
    fn reset_flag_marks_and_clears_per_database() {
        // Unique names: the flag set is a process-wide static shared by tests.
        assert!(!reset_pending("reset-flag-test-a"));
        mark_reset_pending("reset-flag-test-a");
        assert!(reset_pending("reset-flag-test-a"));
        assert!(!reset_pending("reset-flag-test-b"));
        clear_reset_pending("reset-flag-test-a");
        assert!(!reset_pending("reset-flag-test-a"));
    }

    /// A `state` worker that answers only while `open` has permits.
    #[derive(Clone)]
    struct State {
        calls: Arc<Mutex<Vec<String>>>,
        stored: Arc<Mutex<Value>>,
        open: Arc<tokio::sync::Semaphore>,
    }

    impl State {
        fn count(&self, function_id: &str) -> usize {
            let calls = self.calls.lock().unwrap();
            calls.iter().filter(|c| *c == function_id).count()
        }

        fn stored_sql(&self) -> Vec<String> {
            let stored = self.stored.lock().unwrap();
            let entries = stored.as_array().into_iter().flatten();
            entries
                .map(|e| e["sql"].as_str().unwrap().to_string())
                .collect()
        }
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never: {what}");
    }

    async fn recording(db: &str, max_entries: usize, fails: bool) -> (AppState, State) {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let state = State {
            calls: Default::default(),
            stored: Default::default(),
            open: Arc::new(tokio::sync::Semaphore::new(0)),
        };
        let worker = state.clone();
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let hello = json!({ "type": "workerregistered", "worker_id": "w", "features": [] });
            let _ = socket.send(Message::Text(hello.to_string().into())).await;
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(call) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                    continue;
                };
                let function_id = call["function_id"].as_str().unwrap_or_default();
                if call["type"] != "invokefunction" || !function_id.starts_with("state::") {
                    continue;
                }
                worker.calls.lock().unwrap().push(function_id.to_string());
                worker.open.acquire().await.unwrap().forget();
                let mut reply = json!({ "type": "invocationresult",
                    "invocation_id": call["invocation_id"], "function_id": function_id });
                if fails {
                    reply["error"] = json!({ "code": "function_not_found", "message": "none" });
                } else if function_id == "state::set" {
                    *worker.stored.lock().unwrap() = call["data"]["value"].clone();
                    reply["result"] = json!({});
                } else {
                    reply["result"] = worker.stored.lock().unwrap().clone();
                }
                let _ = socket.send(Message::Text(reply.to_string().into())).await;
            }
        });
        let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
        let pool = SqlitePool::new("sqlite::memory:", &PoolConfig::default()).unwrap();
        let app = AppState {
            pools: Arc::new(RwLock::new([(db.to_string(), Pool::Sqlite(pool))].into())),
            config: Arc::new(RwLock::new(WorkerConfig {
                history_max_entries: max_entries,
                ..Default::default()
            })),
            handles: Default::default(),
            transactions: crate::transaction::TxRegistry::new(),
            log: iii_helpers::observability::Logger::new(),
            row_changes: Some(Arc::new(RowChangeBus::new(Arc::new(iii), 2_000))),
            runtime: Default::default(),
        };
        (app, state)
    }

    async fn run(app: &AppState, db: &str, sql: &str) {
        let req = serde_json::from_value(json!({ "db": db, "sql": sql })).unwrap();
        query::handle(app, req).await.unwrap();
    }

    #[test]
    fn warnings_are_one_per_interval_and_say_how_many_were_left_out() {
        let start = Instant::now();
        let mut limit = WarnLimit::default();
        assert_eq!(limit.admit(start, 5), Some(5), "the first is logged");
        for _ in 0..1_000 {
            assert_eq!(limit.admit(start + WARN_INTERVAL / 2, 2), None);
        }
        assert_eq!(limit.admit(start + WARN_INTERVAL, 3), Some(2_003));
        assert_eq!(limit.admit(start + WARN_INTERVAL, 1), None);
    }

    // Each test has its own database name: the writers are process-wide.
    #[tokio::test]
    async fn queries_during_a_write_go_out_together_in_the_next_one() {
        let db = "history-burst-test";
        let (app, state) = recording(db, 5, false).await;
        run(&app, db, "select 0").await;
        until("the first read", || state.count("state::get") == 1).await;
        for i in 1..=4 {
            run(&app, db, &format!("select {i}")).await;
        }
        state.open.add_permits(1_000);
        until("the burst is stored", || {
            state.stored_sql().last().is_some_and(|s| s == "select 4")
        })
        .await;
        let all: Vec<String> = (0..=4).map(|i| format!("select {i}")).collect();
        assert_eq!(state.stored_sql(), all);
        assert_eq!(state.count("state::get"), 2, "one read for the burst");
        assert_eq!(state.count("state::set"), 2, "one write for the burst");

        // Once the writer has ended, the next query starts another.
        until("the writer ends", || {
            !PENDING.lock().unwrap().contains_key(db)
        })
        .await;
        run(&app, db, "select 5").await;
        until("the later query is stored", || {
            state.stored_sql().last().is_some_and(|s| s == "select 5")
        })
        .await;
        assert_eq!(state.stored_sql().len(), 5);

        // Turned off: no call for the queries that follow.
        app.config.write().await.history_max_entries = 0;
        let calls = state.calls.lock().unwrap().len();
        run(&app, db, "select 6").await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(state.calls.lock().unwrap().len(), calls);
    }

    #[tokio::test]
    async fn steady_queries_do_not_write_back_to_back() {
        let db = "history-steady-test";
        let (app, state) = recording(db, 5, false).await;
        state.open.add_permits(1_000);
        let start = Instant::now();
        for i in 0..60 {
            run(&app, db, &format!("select {i}")).await;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let writes = state.count("state::set") as u128;
        let most = start.elapsed().as_millis() / WRITE_GAP.as_millis() + 1;
        assert!(
            (1..=most).contains(&writes),
            "{writes} writes, at most {most}"
        );
        until("the last query is stored", || {
            state.stored_sql().last().is_some_and(|s| s == "select 59")
        })
        .await;
    }

    #[tokio::test]
    async fn a_state_worker_that_is_down_costs_few_warnings_and_calls() {
        let log = tempfile::NamedTempFile::new().unwrap();
        let sink = Arc::new(log.reopen().unwrap());
        let _guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(sink)
                .finish(),
        );
        let db = "history-down-test";
        let (app, state) = recording(db, 5, true).await;
        run(&app, db, "select 0").await;
        until("the first read", || state.count("state::get") == 1).await;
        for i in 1..=50 {
            run(&app, db, &format!("select {i}")).await;
        }
        // Nothing grows while `state` does not answer.
        let waiting = PENDING.lock().unwrap()[db].len();
        assert_eq!(waiting, 5);
        state.open.add_permits(1_000);
        until("a write failed", || state.count("state::set") >= 2).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let log = std::fs::read_to_string(log.path()).unwrap();
        assert_eq!(log.matches("history not recorded").count(), 1);
        assert!(
            log.contains("entries=1"),
            "the line counts its batch: {log}"
        );
        assert_eq!(log.matches("history unreadable").count(), 1);
        assert_eq!(state.count("state::set"), 2);
    }
}
