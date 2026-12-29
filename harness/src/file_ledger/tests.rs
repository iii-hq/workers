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
            "state::list_groups" => {
                let mut groups: Vec<String> = self.state.keys().map(|(s, _)| s.clone()).collect();
                groups.dedup();
                json!({ "groups": groups })
            }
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
                    // `test::watch` observes the hook of a changed file.
                    let watched = request["id"] == "harness::hook::on-post-file-change";
                    let observers =
                        watched.then(|| json!({ "id": "o_1", "target": "test::watch" }));
                    let observers: Vec<_> = observers.into_iter().collect();
                    json!({ "type": "functionregistered", "id": request["id"],
                        "namespace": "default", "revision": revision,
                        "local_dispatch": true, "observers": observers })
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

    /// `s_main` reads retry.ts and send.ts, once the hook is observed.
    async fn read_both(&self) {
        let hook = crate::hooks::HookPoint::PostFileChange.function_id();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while !self.deps.iii.is_observed(hook) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the hook is observed");
        let paths = [RETRY, SEND];
        let results = paths.map(|path| {
            self.touch(path, READ_MTIME_S);
            json!({ "path": path, "success": true, "content": "a\n", "mtime": READ_MTIME_S })
        });
        let result = crate::call::normalized_result(json!({ "results": results }));
        let (id, arguments) = ("coder::read-file", json!({ "paths": paths }));
        record_result(&self.deps, "s_main", id, &arguments, &result, "e_r", None).await;
    }

    /// `session_id` edits `path` now.
    async fn edit(&self, session_id: &str, path: &str) {
        let result = crate::call::normalized_result(json!({ "results": [
            { "path": path, "success": true, "applied": 1, "change_id": "chg" },
        ] }));
        let (id, arguments) = ("coder::update-file", edit_of(path));
        record_result(&self.deps, session_id, id, &arguments, &result, "e_w", None).await;
        self.touch(path, now_s());
    }

    /// What the hook of a changed file was told.
    async fn told(&self) -> Vec<Value> {
        // Nothing waits for the hook, so the test does.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        self.calls_to("test::watch")
    }
}

fn now_s() -> i64 {
    crate::types::message::AgentMessage::now_ms() / 1000
}

fn edit_of(path: &str) -> Value {
    json!({ "files": [{ "path": path, "ops": [] }] })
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
        Some(StalePaths::from([(
            RETRY.to_string(),
            Some(ChangedBy {
                session_id: "s_w".into(),
                title: Some("Webhook retries".into())
            })
        )]))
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

/// Prevents: a worker that hears of a changed file and not of who changed it,
/// or is given a name nobody knows to be right.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_hears_of_changed_files_and_of_the_conversation_that_wrote_one() {
    let fake = Fake::new().await;
    fake.read_both().await;
    fake.edit("s_w", RETRY).await;
    // An editor saves send.ts.
    let saved = now_s();
    fake.touch(SEND, saved);
    let wrote = fake.data.lock().unwrap().mtimes[RETRY];

    step_notice(&fake.deps, &fake.deps.session().await, &turn("t_2"), 0).await;
    let told = fake.told().await;
    assert_eq!(told.len(), 1, "both in one: {told:?}");
    assert_eq!(
        told[0]["files"],
        json!([
            { "path": RETRY, "writer": { "session_id": "s_w" }, "changed_at": wrote * 1000 },
            { "path": SEND, "changed_at": saved * 1000 },
        ])
    );
    assert_eq!(told[0]["point"], "post_file_change");
    assert_eq!(told[0]["session_id"], "s_main");
    assert_eq!(told[0]["turn_id"], "t_2");
}

/// Prevents: a worker that takes the agent's own edit, or its sub-agent's, for
/// somebody else's and reacts to it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_does_not_hear_of_the_conversations_own_edits() {
    let fake = Fake::new().await;
    fake.data.lock().unwrap().sessions.insert(
        "s_child".into(),
        json!({ "session_id": "s_child", "title": "Child", "message_count": 1,
                "metadata": { "parent_session_id": "s_main" }, "created_at": 1, "updated_at": 2 }),
    );
    let session = fake.deps.session().await;
    fake.read_both().await;
    fake.edit("s_main", RETRY).await;
    fake.edit("s_child", SEND).await;
    step_notice(&fake.deps, &session, &turn("t_2"), 0).await;
    let told = fake.told().await;
    assert!(told.is_empty(), "{told:?}");

    // An editor saves one of them a minute later: that is told.
    let saved = now_s() + 60;
    fake.touch(RETRY, saved);
    step_notice(&fake.deps, &session, &turn("t_3"), 0).await;
    let told = fake.told().await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(
        told[0]["files"],
        json!([{ "path": RETRY, "changed_at": saved * 1000 }])
    );
}

/// Prevents: one change told again at the next step, turn or edit, and a
/// second change that nobody hears of.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_hears_of_a_change_once() {
    let fake = Fake::new().await;
    let session = fake.deps.session().await;
    fake.read_both().await;
    let saved = now_s();
    fake.touch(RETRY, saved);
    for (turn_id, step) in [("t_2", 0), ("t_2", 0), ("t_2", 1), ("t_3", 0)] {
        step_notice(&fake.deps, &session, &turn(turn_id), step).await;
    }
    check_before_edit(&fake.deps, &session, &turn("t_3"), &edit_of(RETRY)).await;
    assert_eq!(fake.told().await.len(), 1);

    fake.touch(RETRY, saved + 60);
    check_before_edit(&fake.deps, &session, &turn("t_3"), &edit_of(RETRY)).await;
    let told = fake.told().await;
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!(
        told[1]["files"],
        json!([{ "path": RETRY, "changed_at": (saved + 60) * 1000 }])
    );
    assert_eq!(told[1]["turn_id"], "t_3");
}

/// The look at what was read is a call of the harness's own. For a session
/// held to its folder it stays in there, as the session's calls do.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_files_of_a_held_session_are_looked_at_in_its_folder() {
    for (held, boundary) in [(true, "workspace"), (false, "configured_roots")] {
        let fake = Fake::new().await;
        let deps = &fake.deps;
        let result = crate::call::normalized_result(json!({ "results": [
            { "path": RETRY, "success": true, "content": "a\n", "mtime": READ_MTIME_S },
        ] }));
        let read = json!({ "paths": ["src/webhooks/retry.ts"] });
        let id = "coder::read-file";
        record_result(deps, "s_main", id, &read, &result, "e_1", Some(ROOT)).await;
        fake.touch(RETRY, READ_MTIME_S);
        let mut turn = turn("t_2");
        if held {
            let scope = json!({ "root": ROOT, "boundary": "workspace" });
            turn.options.metadata = Some(json!({ "fs_scope": scope }));
        }
        step_notice(deps, &deps.session().await, &turn, 0).await;
        let calls = fake.calls_to(id);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["fs_scope"]["boundary"], boundary);
    }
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

fn ledger_read_at(read_at_ms: i64) -> Ledger {
    let mut ledger = Ledger::default();
    ledger.record_reads(&[read(RETRY, Some(READ_MTIME_MS))], read_at_ms, "e_read");
    ledger
}

/// Past the cap, the ledgers read least recently go.
#[test]
fn ledgers_past_the_most_recently_read_are_kept() {
    let ledgers: Vec<(String, i64)> = [("s_a", 300), ("s_b", 100), ("s_c", 200), ("s_d", 0)]
        .map(|(id, at)| (id.to_string(), at))
        .to_vec();
    assert!(ledgers_past(ledgers.clone(), 4).is_empty());
    assert_eq!(ledgers_past(ledgers.clone(), 3), ["s_d"]);
    assert_eq!(ledgers_past(ledgers.clone(), 2), ["s_b", "s_d"]);
    assert_eq!(ledgers_past(ledgers, 0).len(), 4);
    assert_eq!(Ledger::default().newest_read_ms(), 0);
}

/// The ledgers are read past the cap only once enough new scopes appeared
/// since the last pass, or after the state worker forgot the empty ones.
#[test]
fn a_ledger_pass_waits_for_new_scopes() {
    assert!(!ledger_pass_due(LEDGERS_KEPT, 0));
    assert!(ledger_pass_due(LEDGERS_KEPT + 1, 0));
    let last = LEDGERS_KEPT + 10;
    assert!(!ledger_pass_due(last, last));
    assert!(!ledger_pass_due(last + LEDGERS_SLACK - 1, last));
    assert!(ledger_pass_due(last + LEDGERS_SLACK, last));
    assert!(ledger_pass_due(last - 1, last));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_ledgers_are_capped() {
    let fake = Fake::new().await;
    let mut scopes = Vec::new();
    {
        let mut data = fake.data.lock().unwrap();
        for i in 0..(LEDGERS_KEPT as i64 + 2) {
            let scope = ledger_scope(&format!("s_{i:04}"));
            data.state.insert(
                (scope.clone(), LEDGER_KEY.into()),
                serde_json::to_value(ledger_read_at(1_000 + i)).unwrap(),
            );
            scopes.push(scope);
        }
        // A deleted ledger's scope, still listed.
        scopes.push(ledger_scope("s_deleted"));
    }
    drop_ledgers_past(&fake.deps, scopes, 2_000).await;
    let data = fake.data.lock().unwrap();
    let kept: Vec<&String> = data
        .state
        .keys()
        .filter(|(scope, _)| scope.starts_with(LEDGER_SCOPE_PREFIX))
        .map(|(scope, _)| scope)
        .collect();
    assert_eq!(kept.len(), LEDGERS_KEPT);
    for gone in ["s_0000", "s_0001"] {
        assert!(!kept.contains(&&ledger_scope(gone)), "{gone}");
    }
    assert!(kept.contains(&&ledger_scope("s_0002")));
}

/// A ledger is a scope of its own, so writing it rewrites no other; it goes
/// with its session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ledger_is_its_own_scope_and_goes_with_its_session() {
    let fake = Fake::new().await;
    save(&fake.deps, "s_main", &ledger()).await;
    save(&fake.deps, "s_other", &ledger_read_at(5)).await;
    {
        let data = fake.data.lock().unwrap();
        let sets: Vec<(String, String)> = data
            .calls
            .iter()
            .filter(|(f, _)| f == "state::set")
            .map(|(_, p)| {
                (
                    p["scope"].as_str().unwrap().into(),
                    p["key"].as_str().unwrap().into(),
                )
            })
            .collect();
        assert_eq!(
            sets,
            [
                (
                    "harness_read_ledger.s_main".to_string(),
                    "ledger".to_string()
                ),
                (
                    "harness_read_ledger.s_other".to_string(),
                    "ledger".to_string()
                ),
            ]
        );
    }
    assert_eq!(load(&fake.deps, "s_main").await, ledger());
    forget(&fake.deps, "s_main", 2_000).await.unwrap();
    assert!(
        !fake
            .data
            .lock()
            .unwrap()
            .state
            .contains_key(&(ledger_scope("s_main"), LEDGER_KEY.into()))
    );
    assert_eq!(load(&fake.deps, "s_main").await, Ledger::default());
    assert_eq!(load(&fake.deps, "s_other").await, ledger_read_at(5));
}

/// A pre-release build's ledgers (one scope, keyed by session) are read
/// where they are until they move, then moved once: a ledger already in its
/// own scope wins, and the old scope empties.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pre_release_ledgers_move_to_their_own_scope() {
    let fake = Fake::new().await;
    {
        let mut data = fake.data.lock().unwrap();
        let mut legacy = serde_json::to_value(ledger()).unwrap();
        legacy["session_id"] = json!("s_old");
        data.state
            .insert((LEGACY_LEDGER_SCOPE.into(), "s_old".into()), legacy);
        data.state.insert(
            (LEGACY_LEDGER_SCOPE.into(), "s_both".into()),
            serde_json::to_value(ledger_read_at(1)).unwrap(),
        );
        data.state.insert(
            (ledger_scope("s_both"), LEDGER_KEY.into()),
            serde_json::to_value(ledger_read_at(2)).unwrap(),
        );
    }
    if !legacy_gone() {
        assert_eq!(load(&fake.deps, "s_old").await, ledger());
    }
    migrate(&fake.deps).await;
    assert!(legacy_gone());
    let data = fake.data.lock().unwrap();
    assert!(
        !data
            .state
            .keys()
            .any(|(scope, _)| scope == LEGACY_LEDGER_SCOPE)
    );
    let moved: Ledger = serde_json::from_value(
        data.state[&(ledger_scope("s_old"), LEDGER_KEY.to_string())].clone(),
    )
    .unwrap();
    assert_eq!(moved, ledger());
    let kept: Ledger = serde_json::from_value(
        data.state[&(ledger_scope("s_both"), LEDGER_KEY.to_string())].clone(),
    )
    .unwrap();
    assert_eq!(kept, ledger_read_at(2));
}

/// What one ledger write costs the state worker's file store, which writes a
/// dirty scope whole (JSON, to a temporary file, renamed): every session's
/// ledgers in one scope, as a pre-release build kept them, against a scope
/// per session. Run with
/// `cargo test --release --lib file_ledger::tests::ledger_write_cost -- --ignored --nocapture`.
#[test]
#[ignore = "a benchmark: run with --release --ignored --nocapture"]
fn ledger_write_cost() {
    use std::io::Write;
    use std::time::Instant;

    fn ledger_with(paths: usize, session: usize) -> Value {
        let mut ledger = Ledger::default();
        for i in 0..paths {
            let path = format!(
                "/home/demo/work/acme/api/src/mod_{:02}/file_{i:05}.ts",
                i % 40
            );
            ledger.files.insert(
                path,
                LedgerEntry {
                    mtime_ms: Some(1_765_200_000_000 + i as i64 * 1000),
                    read_at_ms: 1_765_300_000_000 + (session * 1000 + i) as i64,
                    entry_id: format!("e_t_{session:032x}_{i}_call_0"),
                    stale: false,
                    changed_by: None,
                },
            );
        }
        serde_json::to_value(ledger).unwrap()
    }
    // A flush of one scope, as the file store does it.
    fn flush(dir: &std::path::Path, scope: &serde_json::Map<String, Value>) -> usize {
        let json = serde_json::to_string(scope).unwrap();
        let temp = dir.join("scope.bin.tmp");
        let mut file = std::io::BufWriter::new(std::fs::File::create(&temp).unwrap());
        file.write_all(json.as_bytes()).unwrap();
        file.flush().unwrap();
        drop(file);
        std::fs::rename(&temp, dir.join("scope.bin")).unwrap();
        json.len()
    }
    let dir = tempfile::tempdir().unwrap();
    println!("| layout | ledgers × paths | bytes per write | p50 ms | p95 ms |");
    println!("|---|---|---|---|---|");
    // The test engine's mix (19 ledgers, one of 200 paths, 109 KB), then
    // the cap with small and with full ledgers.
    let mixes: [(&str, Vec<usize>); 4] = [
        ("one scope", {
            let mut v = vec![1, 1, 1, 1, 1, 1, 2, 2, 2, 3, 3, 16, 24, 24, 24, 24, 24, 31];
            v.push(LEDGER_FILES);
            v
        }),
        ("one scope", vec![40; LEDGERS_KEPT]),
        ("one scope", vec![LEDGER_FILES; LEDGERS_KEPT]),
        ("per session", vec![LEDGER_FILES]),
    ];
    for (layout, sizes) in mixes {
        let scope: serde_json::Map<String, Value> = sizes
            .iter()
            .enumerate()
            .map(|(session, paths)| (format!("s_{session:032x}"), ledger_with(*paths, session)))
            .collect();
        let mut times = Vec::new();
        let mut bytes = 0;
        for _ in 0..30 {
            let started = Instant::now();
            bytes = flush(dir.path(), &scope);
            times.push(started.elapsed());
        }
        times.sort();
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        let shape = if sizes.iter().all(|n| *n == sizes[0]) {
            format!("{} × {}", sizes.len(), sizes[0])
        } else {
            format!("{} (test engine's mix)", sizes.len())
        };
        println!(
            "| {layout} | {shape} | {bytes} | {:.2} | {:.2} |",
            ms(times[times.len() / 2]),
            ms(times[times.len() * 95 / 100]),
        );
    }
}
