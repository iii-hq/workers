//! The harness repairs the coarse status of sessions IT runs: one the store
//! still reports `working` with no turn record behind it is set back to
//! `idle`. A session another agent worker runs (`metadata.agent`, e.g. a
//! claude-code sub-agent streaming its own transcript) has no harness turn
//! record by design, so that repair would flip a live `working` to `idle` —
//! and the console would bounce the pane's live state while the agent kept
//! writing. These tests pin that the harness writes NOTHING to such a session:
//! no `idle`, and no corrective write either.
//!
//! A session another harness runs (a stored `harness` other than iii) is
//! repaired from its foreign turn record instead: a running record is left
//! alone, a terminal one is projected, and no record at all ends it as lost.
//! `metadata.agent` outranks the stored harness: provider-claude-code's
//! sub-agent children store `harness: "claude-code"` and have no foreign
//! record of their own, so the lost-turn repair would end every live
//! sub-agent as `error`.
//!
//! Executes the production handlers through an isolated mock SDK transport.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::functions::status::{self, StatusRequest};
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::{RwLock, oneshot};

mod support;
use support::host;

#[derive(Default)]
struct Store {
    /// session id -> session meta (`status`, `metadata`).
    sessions: BTreeMap<String, Value>,
    /// session id -> foreign turn record (`harness_ext_turn`).
    ext_turns: BTreeMap<String, Value>,
    calls: Vec<(String, Value)>,
}

impl Store {
    fn respond(&mut self, function: &str, data: &Value) -> Result<Value, String> {
        self.calls.push((function.into(), data.clone()));
        let sid = data["session_id"].as_str().unwrap_or_default();
        match function {
            // No iii turn record for any session here.
            "state::get" | "harness::state::get" if data["scope"] == "harness_ext_turn" => Ok(self
                .ext_turns
                .get(data["key"].as_str().unwrap_or_default())
                .cloned()
                .unwrap_or(Value::Null)),
            "state::get" | "harness::state::get" => Ok(Value::Null),
            "session::get" => Ok(self
                .sessions
                .get(sid)
                .map(|meta| json!({ "meta": meta }))
                .unwrap_or(Value::Null)),
            "session::list" => {
                let wanted = data["status"].clone();
                let sessions: Vec<Value> = self
                    .sessions
                    .values()
                    .filter(|meta| wanted.is_null() || meta["status"] == wanted)
                    .cloned()
                    .collect();
                Ok(json!({ "sessions": sessions, "next_cursor": null }))
            }
            "session::set-status" => {
                if let Some(meta) = self.sessions.get_mut(sid) {
                    meta["status"] = data["status"].clone();
                }
                Ok(json!({ "ok": true }))
            }
            _ => Err(format!("unexpected mock RPC {function}: {data}")),
        }
    }

    fn status_writes(&self, sid: &str) -> Vec<Value> {
        self.calls
            .iter()
            .filter(|(f, d)| f == "session::set-status" && d["session_id"] == sid)
            .map(|(_, d)| d["status"].clone())
            .collect()
    }
}

struct Stack {
    deps: Deps,
    store: Arc<Mutex<Store>>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Stack {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

impl Stack {
    async fn new() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let store = Arc::new(Mutex::new(Store::default()));
        let (ready_tx, ready_rx) = oneshot::channel();
        let state = store.clone();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let text = |value: Value| {
                tokio_tungstenite::tungstenite::Message::Text(value.to_string().into())
            };
            let mut engine = host::Host::default();
            socket.send(text(host::hello())).await.unwrap();
            let _ = ready_tx.send(());
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(raw) = frame.to_text() else { continue };
                let Ok(message) = serde_json::from_str::<Value>(raw) else {
                    continue;
                };
                if let Some(answer) = engine.answer(&message) {
                    socket.send(text(answer)).await.unwrap();
                    continue;
                }
                if message["type"] != "invokefunction" {
                    continue;
                }
                let function = message["function_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let result = state.lock().unwrap().respond(&function, &message["data"]);
                if message["invocation_id"].is_null() {
                    continue;
                }
                let mut reply = json!({
                    "type": "invocationresult",
                    "invocation_id": message["invocation_id"],
                    "function_id": function,
                });
                match result {
                    Ok(value) => reply["result"] = value,
                    Err(error) => {
                        reply["error"] = json!({ "code": "test_error", "message": error })
                    }
                }
                if socket.send(text(reply)).await.is_err() {
                    break;
                }
            }
        });
        let iii = Arc::new(register_worker(&url, InitOptions::default()));
        ready_rx.await.unwrap();
        let cfg = WorkerConfig {
            session_timeout_ms: 2_000,
            ..WorkerConfig::default()
        };
        let deps = Deps::new(
            iii.clone(),
            Arc::new(RwLock::new(Arc::new(cfg))),
            harness::discovery::new_cell(),
            harness::skills::new_cell(),
            harness::events::TurnEvents::register(&iii),
            harness::hooks::HookRegistry::register(&iii),
        );
        Self {
            deps,
            store,
            server,
        }
    }

    fn session(&self, id: &str, status: &str, metadata: Value) {
        self.store.lock().unwrap().sessions.insert(
            id.into(),
            json!({ "session_id": id, "status": status, "metadata": metadata }),
        );
    }

    fn status_writes(&self, id: &str) -> Vec<Value> {
        self.store.lock().unwrap().status_writes(id)
    }

    /// Wait for background work spawned by a handler to settle.
    async fn settle(&self) {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

const CLAUDE_CHILD: &str = "claude-child";
const HARNESS_CHAT: &str = "harness-chat";

fn claude_child_metadata() -> Value {
    json!({ "agent": "claude-code", "parent_session_id": HARNESS_CHAT })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reconcile_leaves_a_working_session_another_agent_runs_untouched() {
    let stack = Stack::new().await;
    stack.session(CLAUDE_CHILD, "working", claude_child_metadata());

    let wrote = harness::session_status::reconcile(&stack.deps, CLAUDE_CHILD)
        .await
        .expect("reconcile succeeds");

    assert!(!wrote, "no status write for a session another agent runs");
    assert_eq!(stack.status_writes(CLAUDE_CHILD), Vec::<Value>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn harness_status_on_a_running_agent_child_never_flips_it() {
    // The parent chat's sub-agent chip asks `harness::status` about the child
    // while it streams: that read must not touch the child's status at all.
    let stack = Stack::new().await;
    stack.session(CLAUDE_CHILD, "working", claude_child_metadata());

    for _ in 0..3 {
        let report = status::handle(
            &stack.deps,
            StatusRequest {
                session_id: CLAUDE_CHILD.into(),
                verbose: false,
            },
        )
        .await
        .expect("status succeeds");
        assert!(report.is_none(), "the harness has no turn for it");
    }
    stack.settle().await;

    assert_eq!(stack.status_writes(CLAUDE_CHILD), Vec::<Value>::new());
    assert_eq!(
        stack.store.lock().unwrap().sessions[CLAUDE_CHILD]["status"],
        "working"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn boot_sweep_skips_sessions_another_agent_runs() {
    let stack = Stack::new().await;
    stack.session(CLAUDE_CHILD, "working", claude_child_metadata());
    stack.session(HARNESS_CHAT, "working", json!({ "surface": "console" }));

    harness::session_status::sweep(&stack.deps).await;

    assert_eq!(stack.status_writes(CLAUDE_CHILD), Vec::<Value>::new());
    assert_eq!(stack.status_writes(HARNESS_CHAT), vec![json!("idle")]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_harness_session_with_no_record_is_still_repaired_to_idle() {
    // The repair this exists for is unchanged for the harness's own sessions.
    let stack = Stack::new().await;
    stack.session(HARNESS_CHAT, "working", json!({ "surface": "console" }));

    let wrote = harness::session_status::reconcile(&stack.deps, HARNESS_CHAT)
        .await
        .expect("reconcile succeeds");

    assert!(wrote);
    assert_eq!(stack.status_writes(HARNESS_CHAT), vec![json!("idle")]);
}

const FOREIGN_CHAT: &str = "foreign-chat";

impl Stack {
    /// A session another harness runs, as session-manager stores it.
    fn foreign_session(&self, id: &str, status: &str) {
        self.store.lock().unwrap().sessions.insert(
            id.into(),
            json!({ "session_id": id, "status": status, "metadata": {}, "harness": "acp-x" }),
        );
    }

    fn foreign_record(&self, id: &str, status: &str, reason: Option<&str>) {
        self.store.lock().unwrap().ext_turns.insert(
            id.into(),
            json!({
                "session_id": id, "turn_id": "t1", "harness": "acp-x", "namespace": "acp-x",
                "name": "X", "worker": "acp-client", "status": status, "started_at": 1,
                "reason": reason,
            }),
        );
    }

    /// Each `session::set-status` write as `(status, reason)`.
    fn status_payloads(&self, id: &str) -> Vec<(Value, Value)> {
        self.store
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(f, d)| f == "session::set-status" && d["session_id"] == id)
            .map(|(_, d)| (d["status"].clone(), d["reason"].clone()))
            .collect()
    }
}

// Prevents: a foreign session left `working` forever after the harness lost
// its turn record.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_working_foreign_session_without_a_record_is_settled() {
    let stack = Stack::new().await;
    stack.foreign_session(FOREIGN_CHAT, "working");

    let wrote = harness::session_status::reconcile(&stack.deps, FOREIGN_CHAT)
        .await
        .expect("reconcile succeeds");

    assert!(wrote);
    assert_eq!(
        stack.status_payloads(FOREIGN_CHAT),
        vec![(
            json!("error"),
            json!(harness::functions::ext_turn::LOST_TURN_REASON)
        )]
    );
}

// Prevents: the repair flipping a live foreign turn to `idle` while its
// worker still writes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_working_foreign_session_with_a_running_record_is_left_alone() {
    let stack = Stack::new().await;
    stack.foreign_session(FOREIGN_CHAT, "working");
    stack.foreign_record(FOREIGN_CHAT, "running", None);

    let wrote = harness::session_status::reconcile(&stack.deps, FOREIGN_CHAT)
        .await
        .expect("reconcile succeeds");

    assert!(!wrote);
    assert_eq!(stack.status_payloads(FOREIGN_CHAT), Vec::new());
}

// Prevents: a session stuck `working` when the harness died between ending
// the turn's record and writing the status.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_working_foreign_session_with_a_terminal_record_is_projected() {
    for (status, reason, expected) in [
        ("cancelled", None, (json!("done"), json!("stopped"))),
        ("failed", Some("r"), (json!("error"), json!("r"))),
    ] {
        let stack = Stack::new().await;
        stack.foreign_session(FOREIGN_CHAT, "working");
        stack.foreign_record(FOREIGN_CHAT, status, reason);

        let wrote = harness::session_status::reconcile(&stack.deps, FOREIGN_CHAT)
            .await
            .expect("reconcile succeeds");

        assert!(wrote, "{status}");
        assert_eq!(stack.status_payloads(FOREIGN_CHAT), vec![expected]);
    }
}

// Prevents: a chat at its usage limit reading as any other failure after the
// harness restarted between the turn's end and the status write.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repaired_status_keeps_the_failures_code_and_reset() {
    let stack = Stack::new().await;
    stack.foreign_session(FOREIGN_CHAT, "working");
    stack.foreign_record(FOREIGN_CHAT, "failed", Some("limit reached"));
    stack
        .store
        .lock()
        .unwrap()
        .ext_turns
        .get_mut(FOREIGN_CHAT)
        .unwrap()["failure"] = json!({
        "code": "llm.usage_limit", "retryable": false,
        "details": { "usage_limit": true, "window": "week", "resets_at_ms": 7 },
    });

    assert!(
        harness::session_status::reconcile(&stack.deps, FOREIGN_CHAT)
            .await
            .expect("reconcile succeeds")
    );

    let calls = stack.store.lock().unwrap().calls.clone();
    let (_, write) = calls
        .iter()
        .rfind(|(function, _)| function == "session::set-status")
        .expect("the status is written");
    assert_eq!(
        write,
        &json!({
            "session_id": FOREIGN_CHAT, "status": "error", "reason": "limit reached",
            "failure": { "code": "llm.usage_limit", "resets_at_ms": 7 },
        })
    );
}

const SUB_AGENT: &str = "sub-agent-child";
const APP_CHAT: &str = "app-chat";

impl Stack {
    /// A claude-code sub-agent child as provider-claude-code creates it
    /// (`scan_children`): its agent's harness, and `metadata.agent`.
    fn sub_agent_session(&self, id: &str, status: &str) {
        self.store.lock().unwrap().sessions.insert(
            id.into(),
            json!({
                "session_id": id, "status": status, "harness": "claude-code",
                "metadata": {
                    "agent": "claude-code", "parent_session_id": APP_CHAT,
                    "spawned_by": "agent", "read_only": true,
                    "subagent_display": { "name": "Explore", "icon": "search", "color": "teal" },
                    "fs_scope": { "root": "/work" },
                    "claude_agent_id": "a1", "claude_agent_type": "Explore",
                },
            }),
        );
    }

    /// A main conversation the apps start on the claude-code harness: no
    /// `metadata.agent`.
    fn app_conversation(&self, id: &str, status: &str) {
        self.store.lock().unwrap().sessions.insert(
            id.into(),
            json!({
                "session_id": id, "status": status, "harness": "claude-code",
                "metadata": {
                    "fs_scope": { "root": "/work" }, "model": "claude-opus-4-7",
                    "project_id": "p1", "surface": "chat", "thinking_level": "high",
                    "title_by": "model",
                },
            }),
        );
    }

    fn stored_status(&self, id: &str) -> Value {
        self.store.lock().unwrap().sessions[id]["status"].clone()
    }
}

// Prevents: every live claude-code sub-agent shown as failed ("This
// conversation's turn was lost") on the first read of its `working` status.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reconcile_leaves_a_working_sub_agent_child_of_a_foreign_harness_untouched() {
    let stack = Stack::new().await;
    stack.sub_agent_session(SUB_AGENT, "working");

    for _ in 0..3 {
        let wrote = harness::session_status::reconcile(&stack.deps, SUB_AGENT)
            .await
            .expect("reconcile succeeds");
        assert!(!wrote, "no status write for a sub-agent its agent runs");
    }

    assert_eq!(stack.status_payloads(SUB_AGENT), Vec::new());
    assert_eq!(stack.stored_status(SUB_AGENT), "working");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn harness_status_on_a_running_sub_agent_child_never_ends_it_as_lost() {
    // The parent chat's sub-agent chip asks `harness::status` about the
    // child while it streams: no foreign record, no iii record, no write.
    let stack = Stack::new().await;
    stack.sub_agent_session(SUB_AGENT, "working");

    for _ in 0..3 {
        let report = status::handle(
            &stack.deps,
            StatusRequest {
                session_id: SUB_AGENT.into(),
                verbose: false,
            },
        )
        .await
        .expect("status succeeds");
        assert!(report.is_none(), "the harness has no turn for it");
    }
    stack.settle().await;

    assert_eq!(stack.status_payloads(SUB_AGENT), Vec::new());
    assert_eq!(stack.stored_status(SUB_AGENT), "working");
}

// Prevents: the fix for sub-agents leaving the apps' own claude-code
// conversations `working` forever once their record is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_working_app_conversation_on_a_foreign_harness_without_a_record_still_ends_as_lost() {
    let stack = Stack::new().await;
    stack.app_conversation(APP_CHAT, "working");

    let wrote = harness::session_status::reconcile(&stack.deps, APP_CHAT)
        .await
        .expect("reconcile succeeds");

    assert!(wrote);
    assert_eq!(
        stack.status_payloads(APP_CHAT),
        vec![(
            json!("error"),
            json!(harness::functions::ext_turn::LOST_TURN_REASON)
        )]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn boot_sweep_leaves_sub_agent_children_alone_and_repairs_the_rest() {
    let stack = Stack::new().await;
    stack.sub_agent_session(SUB_AGENT, "working");
    stack.app_conversation(APP_CHAT, "working");
    stack.session(HARNESS_CHAT, "working", json!({ "surface": "console" }));

    harness::session_status::sweep(&stack.deps).await;

    assert_eq!(stack.status_payloads(SUB_AGENT), Vec::new());
    assert_eq!(stack.stored_status(SUB_AGENT), "working");
    assert_eq!(
        stack.status_payloads(APP_CHAT),
        vec![(
            json!("error"),
            json!(harness::functions::ext_turn::LOST_TURN_REASON)
        )]
    );
    assert_eq!(stack.status_writes(HARNESS_CHAT), vec![json!("idle")]);
}
