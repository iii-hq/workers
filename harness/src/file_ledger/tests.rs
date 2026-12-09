//! The read ledger (chat-ux W2.2): the judging rules pure, and the whole
//! check over an isolated SDK transport (a fake engine with state, a
//! session store and the ide's `coder::read-file`). No live engine.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message as Frame;

use super::*;
use crate::types::turn::TurnRecord;

const ROOT: &str = "/home/demo/work/acme/api";
const RETRY: &str = "/home/demo/work/acme/api/src/webhooks/retry.ts";
const SEND: &str = "/home/demo/work/acme/api/src/webhooks/send.ts";
/// 2025-12-08 13:20:00 UTC, in seconds and ms.
const READ_MTIME_S: i64 = 1_765_200_000;
const READ_MTIME_MS: i64 = READ_MTIME_S * 1000;

fn read(path: &str, mtime_ms: Option<i64>) -> Touch {
    Touch {
        path: path.into(),
        action: Action::Read,
        from: None,
        change_id: None,
        mtime_ms,
    }
}

/// A ledger that read retry.ts and send.ts at `READ_MTIME_MS + 60 s`.
fn ledger() -> Ledger {
    let mut ledger = Ledger::default();
    ledger.record_reads(
        &[
            read(RETRY, Some(READ_MTIME_MS)),
            read(SEND, Some(READ_MTIME_MS)),
        ],
        READ_MTIME_MS + 60_000,
        "e_read",
    );
    ledger
}

fn writer(session_id: &str, at_ms: i64, path: &str) -> Writer {
    Writer {
        session_id: session_id.into(),
        at_ms,
        path: path.into(),
    }
}

fn mine(id: &str) -> bool {
    id == "s_main" || id == "s_child"
}

#[test]
fn stale_after_external_write() {
    let mut ledger = ledger();
    // An editor saved retry.ts 15 minutes later; send.ts did not move.
    let changed = READ_MTIME_MS + 900_000;
    let stats = [
        (RETRY.to_string(), changed),
        (SEND.to_string(), READ_MTIME_MS),
    ];
    let changes = ledger.judge(&stats, &HashMap::new(), mine);
    assert_eq!(
        changes,
        [Change {
            path: RETRY.into(),
            read_at_ms: READ_MTIME_MS + 60_000,
            mtime_ms: changed,
            changed_by: None,
        }]
    );
    let entry = &ledger.files[RETRY];
    assert!(entry.stale);
    assert_eq!(
        entry.mtime_ms,
        Some(changed),
        "the ledger takes the new mtime"
    );
    assert!(!ledger.files[SEND].stale);
    assert_eq!(
        ledger.stale_paths(),
        StalePaths::from([(RETRY.to_string(), None)])
    );

    assert_eq!(
        model_line(RETRY, Some(ROOT)),
        "src/webhooks/retry.ts changed since you last read it; read it again before editing it."
    );
    assert_eq!(
        model_line("/etc/hosts", Some(ROOT)),
        "/etc/hosts changed since you last read it; read it again before editing it."
    );
    assert_eq!(
        notice_data(&changes[0], Some(ROOT)),
        json!({ "reason": "file-changed", "message": "retry.ts changed since it was read",
                "tone": "info", "path": RETRY, "rel_path": "src/webhooks/retry.ts",
                "read_at_ms": READ_MTIME_MS + 60_000, "mtime_ms": changed })
    );
}

#[test]
fn no_notice_for_own_write() {
    let mut ledger = ledger();
    let read_at = READ_MTIME_MS + 60_000;
    // The conversation's subagent edited retry.ts after the read: its mtime
    // is that write's second.
    let wrote_at = read_at + 30_500;
    let stats = [(RETRY.to_string(), wrote_at - 500)];
    let writers = HashMap::from([(RETRY.to_string(), writer("s_child", wrote_at, RETRY))]);
    assert!(ledger.judge(&stats, &writers, mine).is_empty());
    assert!(!ledger.files[RETRY].stale);
    assert_eq!(ledger.files[RETRY].mtime_ms, Some(wrote_at - 500));

    // An editor saved it a minute after that own write: a change, nobody named.
    let later = wrote_at + 60_000;
    let stats = [(RETRY.to_string(), later)];
    let changes = ledger.judge(&stats, &writers, mine);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].changed_by, None);
}

#[test]
fn changed_by_from_writers_map() {
    let mut ledger = ledger();
    let read_at = READ_MTIME_MS + 60_000;
    let at = read_at + 840_000;
    let stats = [(RETRY.to_string(), at - 400), (SEND.to_string(), at)];
    let writers = HashMap::from([
        (RETRY.to_string(), writer("s_w", at, RETRY)),
        // A write before the read names nobody.
        (SEND.to_string(), writer("s_w", read_at - 1, SEND)),
    ]);
    let changes = ledger.judge(&stats, &writers, mine);
    assert_eq!(changes.len(), 2);
    let retry = changes.iter().find(|c| c.path == RETRY).unwrap();
    assert_eq!(
        retry.changed_by,
        Some(ChangedBy {
            session_id: "s_w".into(),
            title: None
        })
    );
    let send = changes.iter().find(|c| c.path == SEND).unwrap();
    assert_eq!(send.changed_by, None);
    let notice = notice_data(
        &Change {
            changed_by: Some(ChangedBy {
                session_id: "s_w".into(),
                title: Some("Webhook retries".into()),
            }),
            ..retry.clone()
        },
        Some(ROOT),
    );
    assert_eq!(
        notice["changed_by"],
        json!({ "session_id": "s_w", "title": "Webhook retries" })
    );
}

#[test]
fn notice_once_per_change() {
    let mut ledger = ledger();
    let changed = READ_MTIME_MS + 900_000;
    let stats = [(RETRY.to_string(), changed)];
    assert_eq!(ledger.judge(&stats, &HashMap::new(), mine).len(), 1);
    assert!(
        ledger.judge(&stats, &HashMap::new(), mine).is_empty(),
        "the same change tells once"
    );
    let again = [(RETRY.to_string(), changed + 5_000)];
    assert_eq!(
        ledger.judge(&again, &HashMap::new(), mine).len(),
        1,
        "a new change tells again"
    );
}

#[test]
fn stat_batch_capped_at_50() {
    let mut ledger = Ledger::default();
    for i in 0..70_i64 {
        ledger.record_reads(
            &[read(&format!("{ROOT}/f{i}.ts"), Some(READ_MTIME_MS))],
            READ_MTIME_MS + i,
            "e",
        );
    }
    let targets = ledger.stat_targets(None);
    assert_eq!(targets.len(), STAT_BATCH);
    assert_eq!(
        targets[0],
        format!("{ROOT}/f69.ts"),
        "the newest read first"
    );
    assert_eq!(targets[49], format!("{ROOT}/f20.ts"));
    let only = [format!("{ROOT}/f3.ts"), format!("{ROOT}/unread.ts")];
    assert_eq!(ledger.stat_targets(Some(&only)), [format!("{ROOT}/f3.ts")]);

    // The ledger keeps the 200 most recently read paths.
    for i in 70..260_i64 {
        ledger.record_reads(
            &[read(&format!("{ROOT}/f{i}.ts"), None)],
            READ_MTIME_MS + i,
            "e",
        );
    }
    assert_eq!(ledger.files.len(), LEDGER_FILES);
    assert!(!ledger.files.contains_key(&format!("{ROOT}/f59.ts")));
    assert!(ledger.files.contains_key(&format!("{ROOT}/f60.ts")));
}

#[test]
fn reread_clears_stale() {
    let mut ledger = ledger();
    let changed = READ_MTIME_MS + 900_000;
    ledger.judge(&[(RETRY.to_string(), changed)], &HashMap::new(), mine);
    assert!(ledger.files[RETRY].stale);
    ledger.record_reads(&[read(RETRY, Some(changed))], changed + 10_000, "e_reread");
    let entry = &ledger.files[RETRY];
    assert!(!entry.stale);
    assert_eq!(entry.changed_by, None);
    assert_eq!(entry.entry_id, "e_reread");
    assert!(ledger.stale_paths().is_empty());
    // A stat probe or a write is no read.
    let mut edit = read(SEND, None);
    edit.action = Action::Edited;
    let before = ledger.clone();
    ledger.record_reads(&[edit], changed + 20_000, "e_edit");
    assert_eq!(ledger, before);
}

/// `coder::read-file {paths: [{path, stat: true}]}` as the ide answers it
/// (`ReadEntryResult`, `W/ide/src/code/functions/read_file.rs`): `mtime` in
/// seconds per entry; a missing file fails alone.
#[test]
fn stat_answer_from_the_ide() {
    let targets = [
        RETRY.to_string(),
        SEND.to_string(),
        format!("{ROOT}/gone.ts"),
    ];
    let answer = json!({ "results": [
        { "path": RETRY, "success": true, "is_utf8": true, "lines_returned": 0,
          "total_lines": 61, "more_lines": false, "size": 1830, "mode": 420,
          "mtime": READ_MTIME_S + 900 },
        { "path": SEND, "success": true, "is_utf8": true, "lines_returned": 0,
          "total_lines": 40, "more_lines": false, "size": 990, "mode": 420,
          "mtime": READ_MTIME_S },
        { "path": format!("{ROOT}/gone.ts"), "success": false,
          "error": { "code": "C211", "message": "not found" } },
    ] });
    assert_eq!(
        stat_results(&targets, &answer),
        [
            (RETRY.to_string(), READ_MTIME_MS + 900_000),
            (SEND.to_string(), READ_MTIME_MS)
        ]
    );
    assert!(stat_results(&targets, &json!({ "error": "x" })).is_empty());
}

// ── the whole check, over a fake engine ──

#[derive(Default)]
struct Data {
    state: BTreeMap<(String, String), Value>,
    sessions: BTreeMap<String, Value>,
    /// The files' mtimes (seconds), as `coder::read-file` stats them.
    mtimes: BTreeMap<String, i64>,
    calls: Vec<(String, Value)>,
}

impl Data {
    fn rpc(&mut self, function: &str, p: &Value) -> Result<Value, (String, String)> {
        self.calls.push((function.into(), p.clone()));
        let scope = p["scope"].as_str().unwrap_or_default().to_string();
        let key = p["key"].as_str().unwrap_or_default().to_string();
        Ok(match function {
            "state::get" | "harness::state::get" => self
                .state
                .get(&(scope, key))
                .cloned()
                .unwrap_or(Value::Null),
            "state::set" | "harness::state::set" => {
                self.state.insert((scope, key), p["value"].clone());
                json!({ "ok": true })
            }
            "state::delete" => {
                self.state.remove(&(scope, key));
                json!({ "ok": true })
            }
            "state::list_keys" => json!({ "keys": self
                .state
                .keys()
                .filter(|(s, _)| *s == scope)
                .map(|(_, key)| key.clone())
                .collect::<Vec<_>>() }),
            "state::list" => Value::Array(
                self.state
                    .iter()
                    .filter(|((s, _), _)| *s == scope)
                    .map(|(_, value)| value.clone())
                    .collect(),
            ),
            "session::get" => self
                .sessions
                .get(p["session_id"].as_str().unwrap_or_default())
                .map(|meta| json!({ "meta": meta }))
                .unwrap_or(Value::Null),
            "session::append" => json!({ "entry_id": p["entry_id"] }),
            "coder::read-file" => {
                let results: Vec<Value> = p["paths"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|entry| {
                        let path = entry["path"].as_str().unwrap();
                        match self.mtimes.get(path) {
                            Some(mtime) => json!({ "path": path, "success": true,
                                "lines_returned": 0, "mtime": mtime }),
                            None => json!({ "path": path, "success": false,
                                "error": { "code": "C211", "message": "not found" } }),
                        }
                    })
                    .collect();
                json!({ "results": results })
            }
            _ => Value::Null,
        })
    }
}

struct Fake {
    deps: Deps,
    data: Arc<Mutex<Data>>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

impl Fake {
    async fn new() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let data = Arc::new(Mutex::new(Data::default()));
        let shared = data.clone();
        let (ready, wait) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let hello = json!({ "type": "workerregistered", "worker_id": "read-ledger-offline",
                "features": ["observe.v1", "observe.v2", "local-dispatch.v1"] });
            socket
                .send(Frame::Text(hello.to_string().into()))
                .await
                .unwrap();
            let _ = ready.send(());
            let mut revision = 0_u64;
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(text) = frame.to_text() else { continue };
                let Ok(request) = serde_json::from_str::<Value>(text) else {
                    continue;
                };
                let reply = if request["type"] == "registerfunction" {
                    revision += 1;
                    json!({ "type": "functionregistered", "id": request["id"],
                        "namespace": "default", "revision": revision,
                        "local_dispatch": true, "observers": [] })
                } else if request["type"] == "invokefunction" {
                    let function = request["function_id"].as_str().unwrap_or_default();
                    let result = shared.lock().unwrap().rpc(function, &request["data"]);
                    if request["invocation_id"].is_null() {
                        continue;
                    }
                    let mut reply = json!({ "type": "invocationresult",
                        "invocation_id": request["invocation_id"], "function_id": function });
                    match result {
                        Ok(value) => reply["result"] = value,
                        Err((code, message)) => {
                            reply["error"] = json!({ "code": code, "message": message })
                        }
                    }
                    reply
                } else {
                    continue;
                };
                if socket
                    .send(Frame::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        wait.await.unwrap();
        let cfg = crate::config::WorkerConfig {
            session_timeout_ms: 2_000,
            ..crate::config::WorkerConfig::default()
        };
        let deps = Deps::new(
            iii.clone(),
            Arc::new(tokio::sync::RwLock::new(Arc::new(cfg))),
            crate::discovery::new_cell(),
            crate::skills::new_cell(),
            crate::events::TurnEvents::register(&iii),
            crate::hooks::HookRegistry::register(&iii),
        );
        Self { deps, data, server }
    }

    fn calls_to(&self, function: &str) -> Vec<Value> {
        self.data
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(f, _)| f == function)
            .map(|(_, p)| p.clone())
            .collect()
    }

    fn touch(&self, path: &str, mtime_s: i64) {
        self.data
            .lock()
            .unwrap()
            .mtimes
            .insert(path.into(), mtime_s);
    }
}

fn turn(turn_id: &str) -> TurnRecord {
    let mut record = crate::types::turn::tests::record();
    record.session_id = "s_main".into();
    record.turn_id = turn_id.into();
    record.options.metadata = Some(json!({ "fs_scope": { "root": ROOT } }));
    record
}

/// The ledger lives in state, not the transcript: after a compaction
/// summarized the read away, the next turn still notices the change, tells
/// the app once and the model once, and the row goes stale.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ledger_survives_compaction() {
    let fake = Fake::new().await;
    fake.data.lock().unwrap().sessions.insert(
        "s_w".into(),
        json!({ "session_id": "s_w", "title": "Webhook retries", "metadata": {},
                "message_count": 4, "created_at": 1, "updated_at": 2 }),
    );
    let deps = &fake.deps;
    let session = deps.session().await;

    // Turn 1 reads retry.ts (the ide's batch answer) and send.ts.
    let read = crate::call::normalized_result(json!({ "results": [
        { "path": RETRY, "success": true, "content": "a\n", "mtime": READ_MTIME_S },
        { "path": SEND, "success": true, "content": "b\n", "mtime": READ_MTIME_S },
    ] }));
    record_result(
        deps,
        "s_main",
        "coder::read-file",
        &json!({ "paths": ["src/webhooks/retry.ts", "src/webhooks/send.ts"] }),
        &read,
        "e_t1_c_read",
        Some(ROOT),
    )
    .await;
    fake.touch(RETRY, READ_MTIME_S);
    fake.touch(SEND, READ_MTIME_S);
    // Its own edit of send.ts after the read.
    let edit = crate::call::normalized_result(json!({ "results": [
        { "path": SEND, "success": true, "applied": 1, "change_id": "chg_1" },
    ] }));
    record_result(
        deps,
        "s_main",
        "coder::update-file",
        &json!({ "files": [{ "path": "src/webhooks/send.ts", "ops": [] }] }),
        &edit,
        "e_t1_c_edit",
        Some(ROOT),
    )
    .await;
    fake.touch(SEND, crate::types::message::AgentMessage::now_ms() / 1000);

    // A compaction later the transcript no longer holds the read. Another
    // conversation writes retry.ts.
    let other = crate::call::normalized_result(json!({ "results": [
        { "path": RETRY, "success": true, "applied": 2, "change_id": "chg_w" },
    ] }));
    record_result(
        deps,
        "s_w",
        "coder::update-file",
        &json!({ "files": [{ "path": RETRY, "ops": [] }] }),
        &other,
        "e_w",
        None,
    )
    .await;
    fake.touch(
        RETRY,
        crate::types::message::AgentMessage::now_ms() / 1000 + 1,
    );

    let line = step_notice(deps, &session, &turn("t_2"), 0).await;
    assert_eq!(
        line.as_deref(),
        Some(
            "src/webhooks/retry.ts changed since you last read it; read it again before editing it."
        ),
        "send.ts was this conversation's own write"
    );
    let stats = fake.calls_to("coder::read-file");
    assert_eq!(stats.len(), 1, "one stat batch");
    assert_eq!(stats[0]["paths"].as_array().unwrap().len(), 2);
    assert!(
        stats[0]["paths"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["stat"] == true)
    );
    assert_eq!(
        stats[0]["fs_scope"]["root"], ROOT,
        "scoped as the session's calls"
    );
    let notices = fake.calls_to("session::append");
    assert_eq!(notices.len(), 1);
    let data = &notices[0]["custom"]["data"];
    assert_eq!(notices[0]["custom"]["custom_type"], "notice");
    assert_eq!(notices[0]["origin"]["turn_id"], "t_2");
    assert_eq!(data["reason"], "file-changed");
    assert_eq!(data["message"], "retry.ts changed since it was read");
    assert_eq!(data["rel_path"], "src/webhooks/retry.ts");
    assert_eq!(
        data["changed_by"],
        json!({ "session_id": "s_w", "title": "Webhook retries" })
    );
    assert_eq!(
        stale_paths(deps, "s_main").await,
        StalePaths::from([(
            RETRY.to_string(),
            Some(ChangedBy {
                session_id: "s_w".into(),
                title: Some("Webhook retries".into())
            })
        )])
    );

    // The step sent it: the next step and the same turn's step 0 again say nothing.
    clear_pending(deps, "s_main").await;
    assert_eq!(step_notice(deps, &session, &turn("t_2"), 1).await, None);
    assert_eq!(step_notice(deps, &session, &turn("t_2"), 0).await, None);
    assert_eq!(
        fake.calls_to("coder::read-file").len(),
        1,
        "checked once per turn"
    );
    // The next turn stats again and finds nothing new.
    assert_eq!(step_notice(deps, &session, &turn("t_3"), 0).await, None);
    assert_eq!(fake.calls_to("session::append").len(), 1);

    // An edit of retry.ts checks it first; a new change is told at the next step.
    fake.touch(
        RETRY,
        crate::types::message::AgentMessage::now_ms() / 1000 + 120,
    );
    check_before_edit(
        deps,
        &session,
        &turn("t_3"),
        &json!({ "files": [{ "path": "src/webhooks/retry.ts", "ops": [] }] }),
    )
    .await;
    assert_eq!(fake.calls_to("session::append").len(), 2);
    assert!(step_notice(deps, &session, &turn("t_3"), 1).await.is_some());
}

/// The writers map keeps the newest 5,000 by `at_ms`; the rest are dropped.
#[test]
fn writers_past_the_newest_are_dropped() {
    let writers: Vec<Writer> = (0..5)
        .map(|i| writer("s_main", 100 + i, &format!("/w/{i}")))
        .collect();
    assert!(writers_past(writers.clone(), 5).is_empty());
    let dropped = writers_past(writers, 3);
    let paths: Vec<&str> = dropped.iter().map(|w| w.path.as_str()).collect();
    assert_eq!(paths, ["/w/1", "/w/0"], "the oldest go");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_writers_map_is_capped() {
    let fake = Fake::new().await;
    {
        let mut data = fake.data.lock().unwrap();
        for i in 0..(WRITERS_KEPT as i64 + 3) {
            let path = format!("/w/{i}");
            data.state.insert(
                (WRITERS_SCOPE.to_string(), writer_key(&path)),
                serde_json::to_value(writer("s_main", 1_000 + i, &path)).unwrap(),
            );
        }
    }
    prune_writers(&fake.deps, 2_000).await;
    let data = fake.data.lock().unwrap();
    let kept: Vec<&Value> = data
        .state
        .iter()
        .filter(|((scope, _), _)| scope == WRITERS_SCOPE)
        .map(|(_, value)| value)
        .collect();
    assert_eq!(kept.len(), WRITERS_KEPT);
    for gone in ["/w/0", "/w/1", "/w/2"] {
        assert!(
            !data
                .state
                .contains_key(&(WRITERS_SCOPE.to_string(), writer_key(gone))),
            "{gone}"
        );
    }
    assert!(
        data.state
            .contains_key(&(WRITERS_SCOPE.to_string(), writer_key("/w/3")))
    );
}

fn ledger_of(session_id: Option<&str>, read_at_ms: i64) -> Ledger {
    let mut ledger = Ledger {
        session_id: session_id.map(str::to_string),
        ..Ledger::default()
    };
    ledger.record_reads(&[read(RETRY, Some(READ_MTIME_MS))], read_at_ms, "e_read");
    ledger
}

/// Past the cap, the ledgers that do not name their session go first, then
/// those read least recently.
#[test]
fn ledgers_past_the_most_recently_read_are_kept() {
    let keys: Vec<String> = ["s_a", "s_b", "s_c", "s_old"].map(String::from).to_vec();
    let ledgers = vec![
        ledger_of(Some("s_a"), 300),
        ledger_of(Some("s_b"), 100),
        ledger_of(Some("s_c"), 200),
        ledger_of(None, 900),
    ];
    assert!(ledgers_past(&keys, &ledgers, 4).is_empty());
    assert_eq!(ledgers_past(&keys, &ledgers, 3), ["s_old"]);
    assert_eq!(ledgers_past(&keys, &ledgers, 2), ["s_old", "s_b"]);
    assert_eq!(ledgers_past(&keys, &ledgers, 0).len(), 4);
    assert_eq!(Ledger::default().newest_read_ms(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_ledger_scope_is_capped() {
    let fake = Fake::new().await;
    {
        let mut data = fake.data.lock().unwrap();
        for i in 0..(LEDGERS_KEPT as i64 + 2) {
            let id = format!("s_{i:04}");
            data.state.insert(
                (LEDGER_SCOPE.to_string(), id.clone()),
                serde_json::to_value(ledger_of(Some(&id), 1_000 + i)).unwrap(),
            );
        }
        // A pre-release build's ledger, read last but without its session.
        data.state.insert(
            (LEDGER_SCOPE.to_string(), "s_legacy".into()),
            serde_json::to_value(ledger_of(None, 99_999)).unwrap(),
        );
    }
    prune_ledgers(&fake.deps, 2_000).await;
    let data = fake.data.lock().unwrap();
    let kept: Vec<&String> = data
        .state
        .keys()
        .filter(|(scope, _)| scope == LEDGER_SCOPE)
        .map(|(_, key)| key)
        .collect();
    assert_eq!(kept.len(), LEDGERS_KEPT);
    for gone in ["s_legacy", "s_0000", "s_0001"] {
        assert!(!kept.iter().any(|key| *key == gone), "{gone}");
    }
    assert!(kept.iter().any(|key| *key == "s_0002"));
}

/// A saved ledger names its session, and goes with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deleted_session_forgets_its_ledger() {
    let fake = Fake::new().await;
    save(&fake.deps, "s_main", &ledger()).await;
    let stored = load(&fake.deps, "s_main").await;
    assert_eq!(stored.session_id.as_deref(), Some("s_main"));
    assert_eq!(stored.files.len(), 2);
    forget(&fake.deps, "s_main", 2_000).await.unwrap();
    assert!(
        !fake
            .data
            .lock()
            .unwrap()
            .state
            .contains_key(&(LEDGER_SCOPE.to_string(), "s_main".into()))
    );
    assert_eq!(load(&fake.deps, "s_main").await, Ledger::default());
}
