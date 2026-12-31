#![cfg(feature = "test-fixtures")]
//! ACP v2 with an agent that wants it: which version each process is
//! offered, and what an agent that refuses it gets.

mod support;

use std::time::{Duration, Instant};

use acp_client::config::check_agent;
use acp_client::history::Loaded;
use acp_client::probe::{ProbeTimings, initialize_params, probe};
use acp_client::runtime::{RunTimings, SESSION_SCOPE};
use acp_client::wire::{self, Wire};
use serde_json::{Value, json};
use support::fake_agent::Scripted;
use support::{SLOW, Started, ask_open_echo, boot, boot_with, eventually, fast_run, wants_v2};

fn says_ok() -> Value {
    let ok =
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "ok"}});
    json!({"prompts": [{"updates": [ok]}]})
}

/// The `initialize` params the agent got, every process in order.
fn offers(s: &Started) -> Vec<Value> {
    let log = s.agent.log().into_iter();
    log.filter(|f| f["method"] == "initialize")
        .map(|f| f["params"].clone())
        .collect()
}

fn v1() -> Value {
    initialize_params()
}

fn v2() -> Value {
    wire::initialize_params(Wire::V2)
}

async fn refused(s: &Started) -> bool {
    s.manager.cache("fake").await.unwrap().v2_refused
}

#[tokio::test]
async fn the_probe_offers_2_and_speaks_it() {
    let s = boot(json!({"protocol": 2}), wants_v2(), fast_run()).await;
    assert_eq!(offers(&s), [v2()]);
    let cache = s.manager.cache("fake").await.unwrap();
    assert_eq!(cache.status, acp_client::cache::ProbeStatus::Ready);
    assert_eq!(cache.protocol_version, Some(2));
    assert!(!cache.v2_refused);
    assert!(cache.caps.list && cache.caps.resume && cache.caps.close);
    // The commands came inline in the `session/new` answer.
    let commands = cache.available_commands.clone().unwrap();
    assert_eq!(commands[0]["name"], "review");
    // The options were read with their v1 names.
    assert_eq!(
        cache.model().unwrap().current.as_deref(),
        Some("fake-smart")
    );
}

#[tokio::test]
async fn an_agent_that_answers_1_to_the_offer_of_2_is_started_again_and_offered_1() {
    let s = boot(json!({}), wants_v2(), fast_run()).await;
    assert_eq!(offers(&s), [v2(), v1()]);
    assert_eq!(s.agent.envs().len(), 2, "one process per offer");
    let cache = s.manager.cache("fake").await.unwrap();
    assert_eq!(cache.status, acp_client::cache::ProbeStatus::Ready);
    assert_eq!(cache.protocol_version, Some(1));
    assert!(cache.v2_refused);
}

#[tokio::test]
async fn an_agent_that_answers_an_error_to_the_offer_of_2_is_started_again_and_offered_1() {
    let error = json!({"code": -32602, "message": "Unsupported protocol version"});
    let script = json!({"protocol": 2, "refuse_v2": error});
    let s = boot(script, wants_v2(), fast_run()).await;
    assert_eq!(offers(&s), [v2(), v1()]);
    let cache = s.manager.cache("fake").await.unwrap();
    assert_eq!(cache.status, acp_client::cache::ProbeStatus::Ready);
    assert!(cache.v2_refused);
}

#[tokio::test]
async fn a_sign_in_error_to_the_offer_of_2_is_sign_in_not_a_refusal() {
    let error = json!({"code": -32000, "message": "Authentication required"});
    let script = json!({"protocol": 2, "refuse_v2": error});
    let s = boot(script, wants_v2(), fast_run()).await;
    assert_eq!(offers(&s), [v2()]);
    assert_eq!(s.agent.envs().len(), 1, "no second process");
    let cache = s.manager.cache("fake").await.unwrap();
    assert_eq!(cache.status, acp_client::cache::ProbeStatus::SignIn);
    assert!(!cache.v2_refused);
}

#[tokio::test]
async fn an_answer_with_another_version_fails_the_probe_naming_it() {
    let init = json!({"result": {"protocolVersion": 3}});
    let script = json!({"answers": {"initialize": init}});
    let s = boot(script, wants_v2(), fast_run()).await;
    assert_eq!(offers(&s), [v2()]);
    let cache = s.manager.cache("fake").await.unwrap();
    assert_eq!(cache.status, acp_client::cache::ProbeStatus::Failed);
    let detail = cache.detail.unwrap();
    assert!(detail.contains("version 3"), "{detail}");
    assert!(!cache.v2_refused);
}

#[tokio::test]
async fn after_a_refusal_a_turn_offers_1_once_and_keeps_the_flag() {
    let s = boot(says_ok(), wants_v2(), fast_run()).await;
    assert!(refused(&s).await);
    let before = offers(&s).len();
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(offers(&s)[before..], [v1()]);
    assert!(refused(&s).await, "a v1 offer leaves the flag as it was");
}

#[tokio::test]
async fn a_turn_whose_offer_of_2_is_refused_starts_again_on_1_and_records_it() {
    let s = boot(json!({"protocol": 2}), wants_v2(), fast_run()).await;
    assert!(!refused(&s).await);
    // The agent stopped speaking v2 since the probe.
    s.agent.rewrite(says_ok());
    let before = offers(&s).len();
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(offers(&s)[before..], [v2(), v1()]);
    assert!(refused(&s).await);
    // A later probe offers 2 again, and its answer 2 clears the flag.
    s.agent.rewrite(json!({"protocol": 2}));
    s.manager.probe("fake").await.unwrap();
    assert!(!refused(&s).await);
}

#[tokio::test]
async fn the_probe_asks_auth_status_on_v2_and_a_signed_out_answer_is_sign_in() {
    for (state, status) in [
        ("authenticated", acp_client::cache::ProbeStatus::Ready),
        ("unauthenticated", acp_client::cache::ProbeStatus::SignIn),
    ] {
        let answer = json!({"result": {"state": state}});
        let script =
            json!({"protocol": 2, "auth_status": true, "answers": {"auth/status": answer}});
        let s = boot(script, wants_v2(), fast_run()).await;
        assert_eq!(offers(&s), [v2()], "{state}");
        let log = s.agent.log();
        let methods: Vec<_> = log.iter().filter_map(|f| f["method"].as_str()).collect();
        assert_eq!(methods[..2], ["initialize", "auth/status"], "{state}");
        let cache = s.manager.cache("fake").await.unwrap();
        assert_eq!(cache.status, status, "{state}: {:?}", cache.detail);
        assert!(cache.caps.auth_status && !cache.v2_refused, "{state}");
        if status == acp_client::cache::ProbeStatus::SignIn {
            // The v2 `authMethods` entry's description.
            assert_eq!(
                cache.detail.as_deref(),
                Some("Sign in from this harness's settings (Run `fake login` in the terminal)")
            );
        }
    }
}

#[tokio::test]
async fn an_unknown_auth_status_then_a_signed_out_notification_is_sign_in() {
    for (state, status) in [
        ("unauthenticated", acp_client::cache::ProbeStatus::SignIn),
        ("authenticated", acp_client::cache::ProbeStatus::Ready),
    ] {
        let notified = |method: &str, params: Value| json!({"jsonrpc": "2.0", "method": method, "params": params});
        // Codex's frames: the private one first, which says nothing the probe reads.
        let after = json!([
            notified(
                "_auth/status_update",
                json!({"authStatus": {"kind": "account", "label": "<plan>"}})
            ),
            notified(
                "auth/status_update",
                json!({"state": state, "accounts": [{"label": "<plan>", "active": true}]})
            ),
        ]);
        let script = json!({"protocol": 2, "auth_status": true,
            "answers": {"auth/status": {"result": {"state": "unknown"}}},
            "after": {"auth/status": after}});
        let s = boot(script.clone(), wants_v2(), fast_run()).await;
        let cache = s.manager.cache("fake").await.unwrap();
        assert_eq!(cache.status, status, "{state}: {:?}", cache.detail);
        // Signed out or not, the probe closes the session it made.
        let closed = s.agent.log().iter().any(|f| f["method"] == "session/close");
        assert!(closed, "{state}");
        if status == acp_client::cache::ProbeStatus::SignIn {
            assert_eq!(
                cache.detail.as_deref(),
                Some("Sign in from this harness's settings (Run `fake login` in the terminal)")
            );
        }
        // A `session/new` refused for another reason: the notice still decides.
        let mut refusing = script;
        refusing["answers"]["session/new"] = json!({"error": {"code": -32603, "message": "boom"}});
        let s = boot(refusing, wants_v2(), fast_run()).await;
        let cache = s.manager.cache("fake").await.unwrap();
        let expected = match state {
            "unauthenticated" => acp_client::cache::ProbeStatus::SignIn,
            _ => acp_client::cache::ProbeStatus::Failed,
        };
        assert_eq!(cache.status, expected, "{state}: {:?}", cache.detail);
    }
}

#[tokio::test]
async fn a_signed_out_notification_then_a_signed_in_one_is_not_sign_in() {
    let notified = |state: &str| json!({"jsonrpc": "2.0", "method": "auth/status_update", "params": {"state": state}});
    let script = json!({"protocol": 2, "auth_status": true,
        "answers": {"auth/status": {"result": {"state": "unknown"}}},
        "after": {"auth/status": [notified("unauthenticated"), notified("authenticated")]}});
    let s = boot(script.clone(), wants_v2(), fast_run()).await;
    let cache = s.manager.cache("fake").await.unwrap();
    assert_eq!(
        cache.status,
        acp_client::cache::ProbeStatus::Ready,
        "{:?}",
        cache.detail
    );
    let mut refusing = script;
    refusing["answers"]["session/new"] = json!({"error": {"code": -32603, "message": "boom"}});
    let s = boot(refusing, wants_v2(), fast_run()).await;
    let cache = s.manager.cache("fake").await.unwrap();
    assert_eq!(
        cache.status,
        acp_client::cache::ProbeStatus::Failed,
        "{:?}",
        cache.detail
    );
}

/// A probe of `script` on v2 with a 5 s window, and how long it took.
async fn probe_v2(script: Value) -> (acp_client::cache::AgentCache, Scripted, Duration) {
    let agent = Scripted::new(script);
    let mut raw = agent.entry();
    raw["protocol"] = json!(2);
    let entry = check_agent("fake", &raw).unwrap();
    let timings = ProbeTimings {
        usage_wait: Duration::from_secs(5),
        ..ProbeTimings::default()
    };
    let path = std::env::var("PATH").ok();
    let started = Instant::now();
    let cache = probe(&entry, None, &[], path.as_deref(), &timings).await;
    (cache, agent, started.elapsed())
}

#[tokio::test]
async fn a_v2_probe_ends_once_the_commands_are_in() {
    let (cache, _agent, elapsed) = probe_v2(json!({"protocol": 2})).await;
    assert!(elapsed < Duration::from_secs(5), "took {elapsed:?}");
    assert_eq!(cache.status, acp_client::cache::ProbeStatus::Ready);
    assert_eq!(cache.protocol_version, Some(2));
    let commands = cache.available_commands.clone().unwrap();
    assert!(commands.iter().any(|c| c["name"] == "review"));
    assert_eq!(cache.context_size, None);
}

#[tokio::test]
async fn a_v2_sign_in_notice_before_the_session_answer_is_sign_in_without_the_wait() {
    // Codex's order: the notice is written before the `session/new` answer.
    let notice = json!({"jsonrpc": "2.0", "method": "auth/status_update", "params": {"state": "unauthenticated"}});
    let script = json!({"protocol": 2, "auth_status": true,
        "answers": {"auth/status": {"result": {"state": "unknown"}}},
        "before": {"session/new": [notice]}});
    let (cache, agent, elapsed) = probe_v2(script).await;
    assert_eq!(
        cache.status,
        acp_client::cache::ProbeStatus::SignIn,
        "{:?}",
        cache.detail
    );
    assert_eq!(
        cache.detail.as_deref(),
        Some("Sign in from this harness's settings (Run `fake login` in the terminal)")
    );
    assert!(agent.log().iter().any(|f| f["method"] == "session/close"));
    assert!(elapsed < Duration::from_secs(5), "took {elapsed:?}");
}

#[tokio::test]
async fn a_probe_with_no_answer_to_the_offer_of_2_keeps_the_refusal() {
    let s = boot(json!({}), wants_v2(), fast_run()).await;
    assert!(refused(&s).await);
    let internal = json!({"error": {"code": -32603, "message": "boom"}});
    for script in [
        json!({"exit_on_start": 1}),
        json!({"answers": {"initialize": internal}}),
    ] {
        s.agent.rewrite(script.clone());
        s.manager.probe("fake").await.unwrap();
        let cache = s.manager.cache("fake").await.unwrap();
        assert_eq!(
            cache.status,
            acp_client::cache::ProbeStatus::Failed,
            "{script}"
        );
        assert!(cache.v2_refused, "{script}");
    }
}

#[tokio::test]
async fn protocol_v2_off_offers_1_everywhere() {
    let top = json!({"protocol_v2": false});
    let script = json!({"protocol": 2, "prompts": says_ok()["prompts"]});
    let s = boot_with(script, wants_v2(), top, fast_run(), None).await;
    assert_eq!(s.manager.entry("fake").await.unwrap().protocol, 1);
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(offers(&s), [v1(), v1()]);
    assert!(!refused(&s).await);
}

/// What `acp-fake::harness::sessions` answers for the sessions in `folder`.
async fn sessions(s: &Started) -> Value {
    let cwd = s.folder.path().canonicalize().unwrap();
    let payload = json!({"cwd": cwd});
    s.host
        .invoke("acp-fake::harness::sessions", payload)
        .await
        .unwrap()
}

fn listing(s: &Started) -> Value {
    let cwd = s.folder.path().canonicalize().unwrap();
    let row = json!({"sessionId": "ses_1", "cwd": cwd, "title": "Earlier", "updatedAt": "2026-12-11T10:00:00Z"});
    json!({"result": {"sessions": [row], "nextCursor": null}})
}

#[tokio::test]
async fn the_sessions_list_works_on_a_v2_connection() {
    let s = boot(json!({"protocol": 2}), wants_v2(), fast_run()).await;
    s.agent
        .rewrite(json!({"protocol": 2, "answers": {"session/list": listing(&s)}}));
    let answer = sessions(&s).await;
    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(answer["sessions"][0]["agent_session_id"], "ses_1");
    assert_eq!(s.methods(), ["initialize", "session/list"]);
    assert_eq!(s.log()[0]["params"], v2());
}

#[tokio::test]
async fn a_sessions_list_whose_offer_of_2_is_refused_starts_again_on_1() {
    let s = boot(json!({"protocol": 2}), wants_v2(), fast_run()).await;
    let error = json!({"code": -32602, "message": "no"});
    s.agent.rewrite(
        json!({"protocol": 2, "refuse_v2": error, "answers": {"session/list": listing(&s)}}),
    );
    let answer = sessions(&s).await;
    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(s.methods(), ["initialize", "initialize", "session/list"]);
    assert_eq!(offers(&s)[1..], [v2(), v1()]);
    assert!(refused(&s).await);
}

#[tokio::test]
async fn a_history_load_whose_offer_of_2_is_refused_starts_again_on_1() {
    let s = boot(json!({"protocol": 2}), wants_v2(), fast_run()).await;
    let old =
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "old"}});
    s.agent.rewrite(json!({"before": {"session/load": [old]}}));
    let entry = s.manager.entry("fake").await.unwrap();
    let folder = s.folder.path().display().to_string();
    let loaded = s.manager.load_history(&entry, "ses_7", &folder).await;
    assert!(matches!(loaded, Loaded::Replayed(_)), "{loaded:?}");
    assert_eq!(s.methods(), ["initialize", "initialize", "session/load"]);
    assert_eq!(offers(&s)[1..], [v2(), v1()]);
    assert!(refused(&s).await);
}

/// Codex's replay of a session with a steer, in its order: the person's
/// message, the agent's text, the steer, a command whose call completes
/// before its terminal output, a child's own traffic, the final text. Every
/// history frame comes first, then the root's replay_complete, then the
/// children's, then the live frames held back during the replay.
fn codex_replay() -> Vec<Value> {
    vec![
        json!({"sessionUpdate": "user_message", "messageId": "client-user-1", "content": [], "_meta": null}),
        json!({"sessionUpdate": "user_message_chunk", "messageId": "client-user-1",
            "content": {"type": "text", "text": "List the files"}}),
        json!({"sessionUpdate": "agent_message_chunk", "messageId": "item-agent-1",
            "content": {"type": "text", "text": "I'll run ls."}}),
        json!({"sessionUpdate": "user_message", "messageId": "client-user-2", "content": [], "_meta": null}),
        json!({"sessionUpdate": "user_message_chunk", "messageId": "client-user-2",
            "content": {"type": "text", "text": "Only the top folder"}}),
        json!({"sessionUpdate": "terminal_update", "terminalId": "item-cmd-1", "command": "ls",
            "cwd": "/workspace", "_meta": null}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "item-cmd-1", "name": "exec_command",
            "title": "ls", "kind": "execute", "status": "completed",
            "content": [{"type": "terminal", "terminalId": "item-cmd-1"}], "locations": null,
            "rawInput": {"command": "ls", "cwd": "/workspace"}, "rawOutput": null,
            "capabilities": null, "_meta": null}),
        json!({"session": "child-1", "sessionUpdate": "agent_message_chunk", "messageId": "child-msg",
            "content": {"type": "text", "text": "child text"}}),
        // "README.md\r\n"
        json!({"sessionUpdate": "terminal_update", "terminalId": "item-cmd-1",
            "output": {"data": "UkVBRE1FLm1kDQo="}, "exitStatus": {"exitCode": 0, "signal": null}}),
        json!({"sessionUpdate": "agent_message_chunk", "messageId": "item-agent-2",
            "content": {"type": "text", "text": "One file."}}),
        json!({"sessionUpdate": "replay_complete"}),
        json!({"session": "child-1", "sessionUpdate": "replay_complete"}),
        json!({"sessionUpdate": "session_info_update", "title": "List the files"}),
        json!({"sessionUpdate": "notice", "severity": "warning", "title": "Model is overloaded"}),
        json!({"sessionUpdate": "usage_update", "used": 1200, "size": 200000}),
        json!({"sessionUpdate": "state_update", "state": "idle", "background": []}),
    ]
}

/// Codex's answer to `session/resume`: no `sessionId`.
fn codex_resume_answer() -> Value {
    json!({"result": {
        "configOptions": [{"configId": "model", "name": "Model", "category": "model", "type": "select",
            "currentValue": "fake-smart", "options": [{"value": "fake-smart", "name": "Smart"}]}],
        "availableCommands": [{"name": "review", "description": "Review the changes",
            "input": {"hint": "[branch]", "type": "text"}, "type": "command"}],
    }})
}

async fn load_v2_history(replay: Vec<Value>) -> (Started, Loaded) {
    let s = boot(json!({"protocol": 2}), wants_v2(), fast_run()).await;
    s.agent
        .rewrite(json!({"protocol": 2, "before": {"session/resume": replay},
            "answers": {"session/resume": codex_resume_answer()}}));
    let entry = s.manager.entry("fake").await.unwrap();
    let folder = s.folder.path().display().to_string();
    let loaded = s.manager.load_history(&entry, "ses_7", &folder).await;
    (s, loaded)
}

#[tokio::test]
async fn a_history_load_on_v2_resumes_with_a_replay_from_the_start() {
    let (s, loaded) = load_v2_history(codex_replay()).await;
    let Loaded::Replayed(history) = loaded else {
        panic!("{loaded:?}");
    };
    assert_eq!(s.methods(), ["initialize", "session/resume"]);
    let folder = s.folder.path().display().to_string();
    assert_eq!(
        logged(&s, "session/resume"),
        [
            json!({"sessionId": "ses_7", "cwd": folder, "mcpServers": [],
            "replayFrom": {"type": "start"}})
        ]
    );
    // The child's text and the live frames after the replay are left out.
    let text = |t: &str| json!([{"type": "text", "text": t}]);
    let call = json!([{"type": "function_call", "id": "item-cmd-1", "function_id": "agent::execute",
        "arguments": {"title": "ls", "kind": "execute", "progress": "",
            "input": {"command": "ls", "cwd": "/workspace"}}}]);
    let rows: Vec<(&str, &Value)> = history
        .rows
        .iter()
        .map(|r| (r["role"].as_str().unwrap(), &r["content"]))
        .collect();
    assert_eq!(
        rows,
        [
            ("user", &text("List the files")),
            ("assistant", &text("I'll run ls.")),
            ("user", &text("Only the top folder")),
            ("assistant", &call),
            ("function_result", &text("README.md\n")),
            ("assistant", &text("One file.")),
        ]
    );
    assert_eq!(history.rows[4]["function_call_id"], "item-cmd-1");
    assert_eq!(history.messages, 4);
    assert_eq!(history.first_message.as_deref(), Some("List the files"));
}

#[tokio::test]
async fn an_empty_history_on_v2_loads_no_rows() {
    let replay = vec![
        json!({"sessionUpdate": "replay_complete"}),
        json!({"sessionUpdate": "state_update", "state": "idle", "background": []}),
    ];
    let (s, loaded) = load_v2_history(replay).await;
    let Loaded::Replayed(history) = loaded else {
        panic!("{loaded:?}");
    };
    assert!(history.rows.is_empty(), "{:?}", history.rows);
    assert_eq!(history.messages, 0);
    assert_eq!(s.methods(), ["initialize", "session/resume"]);
}

#[tokio::test]
async fn adopt_with_history_on_v2_writes_the_replay() {
    let s = boot(json!({"protocol": 2}), wants_v2(), fast_run()).await;
    s.agent.rewrite(
        json!({"protocol": 2, "before": {"session/resume": codex_replay()},
            "answers": {"session/resume": codex_resume_answer()}}),
    );
    // The chat exists and has no message yet.
    s.host.answer_with("session::get", |payload| {
        Ok(json!({"meta": {"session_id": payload["session_id"], "message_count": 0}}))
    });
    let req = acp_client::runtime::AdoptRequest {
        session_id: "s1".into(),
        agent_session_id: "ses_7".into(),
        cwd: s.folder.path().display().to_string(),
        history: true,
    };
    let answer = s.manager.adopt("fake", req).await.unwrap();
    let acp_client::runtime::AdoptResponse::Adopted { history: Some(h) } = answer else {
        panic!("{answer:?}");
    };
    assert_eq!(h.history, acp_client::history::HistoryStatus::Loaded);
    assert_eq!(h.messages, 4);
    assert_eq!(s.methods(), ["initialize", "session/resume"]);
    let written = s.host.calls().into_iter();
    let rows: Vec<Value> = written
        .filter(|(id, _)| id == "session::append-many")
        .flat_map(|(_, p)| p["messages"].as_array().cloned().unwrap_or_default())
        .collect();
    let text = Value::Array(rows).to_string();
    assert!(text.contains("README.md"), "{text}");
}

fn msg(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn thought(text: &str) -> Value {
    json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": text}})
}

fn state(state: &str) -> Value {
    json!({"sessionUpdate": "state_update", "state": state, "background": []})
}

/// A v2 agent whose prompts run `steps`.
fn v2_steps(steps: Value) -> Value {
    json!({"protocol": 2, "prompts": steps})
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    s.log()
        .into_iter()
        .filter(|f| f["method"] == method)
        .map(|f| f["params"].clone())
        .collect()
}

fn entry(s: &Started, id: &str) -> Option<Value> {
    s.host.transcript("s1").into_iter().find(|e| e["id"] == id)
}

fn ids(s: &Started) -> Vec<String> {
    let entries = s.host.transcript("s1").into_iter();
    entries
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect()
}

async fn run_turn(s: &Started, turn: &str, extra: Value) -> Value {
    s.turn("s1", turn, extra).await.unwrap();
    s.completed("s1", turn).await
}

#[tokio::test]
async fn a_v2_turn_streams_and_ends_on_idle_not_on_the_prompt_answer() {
    let call = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "kind": "execute", "title": "Run ls", "rawInput": {"command": "ls"}, "status": "pending"});
    let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "a.txt"}}]});
    let usage = json!({"sessionUpdate": "usage_update", "used": 1200, "size": 200000});
    // Codex's order: running, then the answer; every update comes after the answer.
    let updates = [
        thought("Thinking"),
        msg("Hel"),
        msg("lo"),
        call,
        done,
        msg("Done"),
        usage,
    ];
    let s = boot(
        v2_steps(json!([{"delay_ms": 30, "updates": updates}])),
        wants_v2(),
        fast_run(),
    )
    .await;
    let completed = run_turn(&s, "t1", json!({})).await;
    assert_eq!(
        completed,
        json!({"session_id": "s1", "turn_id": "t1", "kind": "completed", "status": "completed",
               "context": {"used": 1200, "size": 200000}})
    );
    assert_eq!(logged(&s, "initialize"), [v2()]);
    assert_eq!(
        logged(&s, "session/prompt"),
        [json!({"sessionId": "fake-1", "prompt": [{"type": "text", "text": "hi"}]})]
    );
    assert_eq!(ids(&s), ["e_t1_1_assistant", "e_t1_c1", "e_t1_2_assistant"]);
    let first = &entry(&s, "e_t1_1_assistant").unwrap()["message"];
    assert_eq!(
        first["content"],
        json!([
            {"type": "thinking", "text": "Thinking"},
            {"type": "text", "text": "Hello"},
            {"type": "function_call", "id": "c1", "function_id": "agent::execute",
             "arguments": {"title": "Run ls", "kind": "execute", "input": {"command": "ls"}}},
        ])
    );
    let result = &entry(&s, "e_t1_c1").unwrap()["message"];
    assert_eq!(
        result["content"],
        json!([{"type": "text", "text": "a.txt"}])
    );
    // Written after the answer, still this turn's: the idle ended it.
    let last = &entry(&s, "e_t1_2_assistant").unwrap()["message"];
    assert_eq!(last["content"], json!([{"type": "text", "text": "Done"}]));
    assert_eq!(last["stop_reason"], "end");
}

#[tokio::test]
async fn a_turn_with_codexs_own_frames_and_idle_completes_and_keeps_its_usage_out() {
    let user = json!({"sessionUpdate": "user_message_chunk", "messageId": "client-user-1",
        "content": {"type": "text", "text": "hi"}});
    let cursor = json!({"sessionUpdate": "cursor_update", "cursorId": "cursor-1",
        "capabilities": {"fork": {}},
        "anchor": {"type": "user_message", "messageId": "client-user-1", "position": "before"}});
    let idle = json!({"sessionUpdate": "state_update", "state": "idle", "stopReason": "end_turn",
        "background": [],
        "usage": {"totalTokens": 10, "inputTokens": 6, "cachedReadTokens": 0, "cachedWriteTokens": 0,
            "outputTokens": 4, "thoughtTokens": 0},
        "_meta": {"quota": {"token_count": {"used": 1}, "model_usage": []}}});
    let script = json!({"protocol": 2,
        "before": {"session/prompt": [state("running"),
            {"sessionUpdate": "session_info_update", "title": "hi"}, user, cursor]},
        "answers": {"session/prompt": {"result": {"messageId": "client-user-1"}}},
        "after": {"session/prompt": [msg("Hello"), idle]}});
    let s = boot(script, wants_v2(), fast_run()).await;
    let completed = run_turn(&s, "t1", json!({})).await;
    assert_eq!(completed["status"], "completed", "{completed}");
    assert_eq!(ids(&s), ["e_t1_1_assistant"]);
    let reply = &entry(&s, "e_t1_1_assistant").unwrap()["message"];
    assert_eq!(reply["content"], json!([{"type": "text", "text": "Hello"}]));
    let written = format!("{completed} {:?}", s.host.transcript("s1"));
    for key in ["usage", "quota", "Tokens", "token_count"] {
        assert!(!written.contains(key), "{key}: {written}");
    }
}

#[tokio::test]
async fn a_local_slash_command_answered_before_it_runs_ends_on_its_idle() {
    // The fake answers, then goes running: a local command's order.
    let script =
        v2_steps(json!([{"local": true, "delay_ms": 30, "updates": [msg("Plan mode is on.")]}]));
    let s = boot(script, wants_v2(), fast_run()).await;
    let plan = json!({"message": {"role": "user", "content": [{"type": "text", "text": "/plan"}], "timestamp": 0}});
    assert_eq!(run_turn(&s, "t1", plan).await["status"], "completed");
    assert_eq!(
        logged(&s, "session/prompt"),
        [json!({"sessionId": "fake-1", "prompt": [{"type": "text", "text": "/plan"}]})]
    );
    let reply = &entry(&s, "e_t1_1_assistant").unwrap()["message"];
    assert_eq!(
        reply["content"],
        json!([{"type": "text", "text": "Plan mode is on."}])
    );
}

#[tokio::test]
async fn an_idle_left_from_before_the_answer_does_not_end_the_turn() {
    let old = json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "fake-1", "update": {"sessionUpdate": "state_update", "state": "idle", "stopReason": "end_turn", "background": []}}});
    let script = v2_steps(json!([{"raw": [old], "delay_ms": 30, "updates": [msg("fresh")]}]));
    let s = boot(script, wants_v2(), fast_run()).await;
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    let reply = &entry(&s, "e_t1_1_assistant").unwrap()["message"];
    assert_eq!(reply["content"], json!([{"type": "text", "text": "fresh"}]));
}

#[tokio::test]
async fn an_error_idle_fails_the_turn_with_the_agents_message() {
    let failed = json!({"code": -32603, "message": "Codex turn failed."});
    let auth = json!({"code": -32000, "message": "Authentication required"});
    let script = v2_steps(json!([
        {"updates": [msg("Working")], "idle_error": failed},
        {"idle_error": auth},
    ]));
    let s = boot(script, wants_v2(), fast_run()).await;
    let completed = run_turn(&s, "t1", json!({})).await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(completed["reason"], "Codex turn failed.");
    assert!(completed.get("error_kind").is_none(), "{completed}");
    // -32000 still means sign-in.
    let completed = run_turn(&s, "t2", json!({})).await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(completed["error_kind"], "auth_required");
}

#[tokio::test]
async fn an_error_answer_to_the_prompt_fails_the_turn() {
    let rejected = json!({"code": -32602, "message": "Unsupported content block type"});
    let s = boot(
        v2_steps(json!([{"error": rejected}])),
        wants_v2(),
        fast_run(),
    )
    .await;
    let completed = run_turn(&s, "t1", json!({})).await;
    assert_eq!(completed["status"], "failed");
    assert_eq!(completed["reason"], "Unsupported content block type");
}

#[tokio::test]
async fn a_prompt_rejected_after_its_turn_started_fails_at_the_turns_idle_with_the_tail_inside() {
    let rejected = json!({"code": -32603, "message": "The prompt ended before Codex recorded the user message"});
    let call = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "kind": "execute",
        "title": "Run ls", "rawInput": {"command": "ls"}, "status": "in_progress"});
    let closer =
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "failed"});
    let script = v2_steps(json!([
        {"reject": rejected, "delay_ms": 30, "updates": [call, closer], "stop_reason": "cancelled"},
        {"updates": [msg("next")]},
    ]));
    let s = boot(script, wants_v2(), fast_run()).await;
    let completed = run_turn(&s, "t1", json!({})).await;
    assert_eq!(completed["status"], "failed", "{completed}");
    assert_eq!(
        completed["reason"],
        "The prompt ended before Codex recorded the user message"
    );
    // The closer belongs to the turn: no card opens again between turns.
    assert!(entry(&s, "e_t1_c1").is_some(), "{:?}", ids(&s));
    assert_eq!(run_turn(&s, "t2", json!({})).await["status"], "completed");
    let next = &entry(&s, "e_t2_1_assistant").unwrap()["message"];
    assert_eq!(next["content"], json!([{"type": "text", "text": "next"}]));
    assert!(
        !ids(&s).iter().any(|id| id.contains("after")),
        "{:?}",
        ids(&s)
    );
}

#[tokio::test]
async fn a_prompt_rejected_after_its_turns_idle_fails_at_once() {
    let rejected = json!({"code": -32603, "message": "not recorded"});
    let script = v2_steps(json!([
        {"reject": rejected, "reject_after_idle": true, "updates": [msg("partial")]},
        {"updates": [msg("next")]},
    ]));
    let s = boot(script, wants_v2(), fast_run()).await;
    let completed = run_turn(&s, "t1", json!({})).await;
    assert_eq!(completed["status"], "failed", "{completed}");
    assert_eq!(completed["reason"], "not recorded");
    assert_eq!(run_turn(&s, "t2", json!({})).await["status"], "completed");
    assert!(
        !ids(&s).iter().any(|id| id.contains("after")),
        "{:?}",
        ids(&s)
    );
}

#[tokio::test]
async fn a_v2_agent_that_goes_quiet_is_stopped() {
    let script = json!({"protocol": 2, "ignore_cancel": true, "prompts": [{"then": "stall"}]});
    let run = RunTimings {
        turn_idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let s = boot(script, wants_v2(), run).await;
    let completed = run_turn(&s, "t1", json!({})).await;
    assert_eq!(completed["status"], "failed", "{completed}");
    assert_eq!(completed["error_kind"], "agent_stalled");
    assert_eq!(logged(&s, "session/cancel").len(), 1);
    eventually("the stalled process is gone", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
}

#[tokio::test]
async fn a_v2_agent_that_goes_quiet_after_rejecting_the_prompt_fails_with_its_error() {
    let rejected = json!({"code": -32603, "message": "The prompt ended before Codex recorded the user message"});
    let script = json!({"protocol": 2, "ignore_cancel": true,
        "prompts": [{"reject": rejected, "updates": [msg("partial")], "then": "stall"}]});
    // Far longer than the agent needs to send its frames, which come at once.
    let run = RunTimings {
        turn_idle: Some(Duration::from_secs(3)),
        ..fast_run()
    };
    let s = boot(script, wants_v2(), run).await;
    let completed = run_turn(&s, "t1", json!({})).await;
    assert_eq!(completed["status"], "failed", "{completed}");
    assert_eq!(
        completed["reason"],
        "The prompt ended before Codex recorded the user message"
    );
    assert!(completed.get("error_kind").is_none(), "{completed}");
}

#[tokio::test]
async fn cancel_ends_a_v2_turn_on_its_cancelled_idle() {
    let meta = json!({"quota": {"token_count": null, "model_usage": []}});
    let script = v2_steps(
        json!([{"updates": [msg("partial")], "then": "stall", "idle_keys": {"_meta": meta}}]),
    );
    let s = boot(script, wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the partial reply", || async {
        entry(&s, "e_t1_1_assistant").is_some()
    })
    .await;
    let payload = json!({"session_id": "s1", "turn_id": "t1", "_caller_worker_id": "w"});
    let cancelled = s.host.invoke("acp-fake::harness::cancel", payload).await;
    assert_eq!(cancelled.unwrap(), json!({"cancelling": true}));
    let completed = s.completed("s1", "t1").await;
    assert_eq!(completed["status"], "cancelled");
    assert_eq!(
        logged(&s, "session/cancel"),
        [json!({"sessionId": "fake-1"})]
    );
    // The cancelled idle ended it, well before the kill deadline.
    assert!(support::agent_running(&s.agent));
    let reply = &entry(&s, "e_t1_1_assistant").unwrap()["message"];
    assert_eq!(reply["stop_reason"], "aborted");
}

#[tokio::test]
async fn model_effort_and_mode_are_set_as_typed_config_options() {
    let extra = json!({"protocol": 2, "mode": "auto"});
    let s = boot(
        v2_steps(json!([{"updates": [msg("ok")]}])),
        extra,
        fast_run(),
    )
    .await;
    let options = json!({"model": "fake-fast", "thinking_level": "high"});
    assert_eq!(run_turn(&s, "t1", options).await["status"], "completed");
    assert_eq!(
        logged(&s, "session/set_config_option"),
        [
            json!({"sessionId": "fake-1", "configId": "model", "type": "id", "value": "fake-fast"}),
            json!({"sessionId": "fake-1", "configId": "reasoning_effort", "type": "id", "value": "high"}),
            json!({"sessionId": "fake-1", "configId": "mode", "type": "id", "value": "auto"}),
        ]
    );
    let methods = s.methods();
    assert!(
        !methods
            .iter()
            .any(|m| m == "session/set_mode" || m == "session/set_model")
    );
}

#[tokio::test]
async fn a_permission_card_asks_the_agents_title_and_says_why() {
    let options = json!([
        {"optionId": "allow_once", "name": "Yes, proceed", "kind": "allow_once"},
        {"optionId": "decline", "name": "No", "kind": "reject_once"},
    ]);
    let request = json!({"method": "session/request_permission", "params": {
        "title": "Run command?", "description": "It lists the files.",
        "subject": {"type": "tool_call", "toolCall": {"toolCallId": "c1", "title": "ls -la", "kind": "execute"}},
        "options": options,
    }});
    let s = boot(
        v2_steps(json!([{"permission": request}])),
        wants_v2(),
        fast_run(),
    )
    .await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the card is written", || async {
        entry(&s, "e_t1_q_t1_1").is_some()
    })
    .await;
    let opened: Vec<Value> = s
        .host
        .calls()
        .into_iter()
        .filter(|(id, _)| id == "harness::ask::open")
        .map(|(_, payload)| payload["request"].clone())
        .collect();
    assert_eq!(
        opened,
        [json!({
            "questions": [{"header": "Permission", "question": "Run command? ls -la",
                           "options": [{"label": "Yes, proceed"}, {"label": "No"}], "free_text": false}],
            "about": {"class": "security", "why": "It lists the files."},
        })]
    );
    let answer = json!({
        "session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1",
        "answers": [{"header": "Permission", "choice": "Yes, proceed"}],
        "dismissed": false, "_caller_worker_id": "w",
    });
    let delivered = s.host.invoke("acp-fake::harness::answer", answer).await;
    assert_eq!(delivered.unwrap(), json!({"delivered": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let answered = s.log().into_iter().find(|f| f["id"] == "perm-1").unwrap();
    assert_eq!(
        answered["result"],
        json!({"outcome": {"outcome": "selected", "optionId": "allow_once"}})
    );
}

#[tokio::test]
async fn a_long_permanent_allow_is_cut_with_a_mark_and_shown_whole() {
    let rule = "Yes, and don't ask again for commands that start with `echo live-check > /tmp/acp-live/outside/marker.txt`";
    let request = json!({"id": 0, "method": "session/request_permission", "params": {
        "title": "Run command?",
        "description": "Allow this exact command to write marker.txt outside the read-only sandbox?",
        "subject": {"type": "tool_call", "toolCall": {"toolCallId": "exec-1f0c",
            "title": "echo live-check > /tmp/acp-live/outside/marker.txt",
            "rawInput": {"command": "echo live-check > /tmp/acp-live/outside/marker.txt", "cwd": "/tmp/acp-live/work"},
            "kind": "execute"}},
        "options": [
            {"optionId": "allow_once", "name": "Yes, proceed", "kind": "allow_once"},
            {"optionId": "accept_execpolicy_amendment", "name": rule, "kind": "allow_always"},
            {"optionId": "cancel", "name": "No, and tell Codex what to do differently", "kind": "reject_once"},
        ],
    }});
    let s = boot(
        v2_steps(json!([{"permission": request}])),
        wants_v2(),
        fast_run(),
    )
    .await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the card is written", || async {
        entry(&s, "e_t1_q_t1_1").is_some()
    })
    .await;
    let opened: Vec<Value> = s
        .host
        .calls()
        .into_iter()
        .filter(|(id, _)| id == "harness::ask::open")
        .map(|(_, payload)| payload["request"]["questions"][0]["options"].clone())
        .collect();
    let cut = format!("{}…", rule.chars().take(79).collect::<String>());
    assert_eq!(
        opened,
        [json!([
            {"label": "Yes, proceed"},
            {"label": cut, "description": "…cp-live/outside/marker.txt`"},
            {"label": "No, and tell Codex what to do differently"},
        ])]
    );
    let answer = json!({
        "session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1",
        "answers": [{"header": "Permission", "choice": cut}],
        "dismissed": false, "_caller_worker_id": "w",
    });
    let delivered = s.host.invoke("acp-fake::harness::answer", answer).await;
    assert_eq!(delivered.unwrap(), json!({"delivered": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    // The worker's own requests carry numeric ids too: the answer is the one with no method.
    let answered = s
        .log()
        .into_iter()
        .find(|f| f["id"] == 0 && f["method"].is_null());
    let answered = answered.expect("the agent got an answer to request 0");
    assert_eq!(
        answered["result"],
        json!({"outcome": {"outcome": "selected", "optionId": "accept_execpolicy_amendment"}})
    );
}

/// The questions of the cards the turn opened.
fn opened_questions(s: &Started) -> Vec<Value> {
    let calls = s.host.calls().into_iter();
    calls
        .filter(|(id, _)| id == "harness::ask::open")
        .map(|(_, payload)| payload["request"]["questions"][0]["question"].clone())
        .collect()
}

#[tokio::test]
async fn a_v1_request_with_the_v2_title_keys_gets_the_usual_card() {
    let request = json!({"method": "session/request_permission", "params": {
        "_v2Title": "Injected?", "_v2Description": "Injected why.",
        "toolCall": {"toolCallId": "c1", "title": "ls -la", "kind": "execute"},
        "options": [
            {"optionId": "allow_once", "name": "Yes", "kind": "allow_once"},
            {"optionId": "decline", "name": "No", "kind": "reject_once"},
        ],
    }});
    // The agent answers the offer of 2 with 1: the turn runs on v1.
    let s = boot(json!({}), wants_v2(), fast_run()).await;
    s.agent
        .rewrite(json!({"prompts": [{"permission": request}]}));
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the card is written", || async {
        entry(&s, "e_t1_q_t1_1").is_some()
    })
    .await;
    assert_eq!(opened_questions(&s), [json!("ls -la")]);
    let calls = s.host.calls().into_iter();
    let opened = calls.filter(|(id, _)| id == "harness::ask::open");
    let abouts: Vec<Value> = opened.map(|(_, p)| p["request"]["about"].clone()).collect();
    assert_eq!(abouts, [json!({"class": "security"})]);
}

#[tokio::test]
async fn command_output_shows_as_progress_and_as_the_tool_result() {
    let opened = json!({"sessionUpdate": "terminal_update", "terminalId": "c1", "command": "ls", "cwd": "/tmp"});
    let call = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "title": "ls", "kind": "execute",
        "status": "in_progress", "content": [{"type": "terminal", "terminalId": "c1"}], "rawInput": {"command": "ls"}});
    // "a.txt\r\nb.txt\r\n"
    let output = json!({"sessionUpdate": "terminal_output_chunk", "terminalId": "c1", "data": "YS50eHQNCmIudHh0DQo="});
    let exited = json!({"sessionUpdate": "terminal_update", "terminalId": "c1", "exitStatus": {"exitCode": 0, "signal": null}});
    let done =
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed"});
    let steps =
        json!([{"delay_ms": 20, "updates": [opened, call, output, exited, done, msg("Listed.")]}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    let first = &entry(&s, "e_t1_1_assistant").unwrap()["message"];
    let call = &first["content"][0];
    assert_eq!(call["function_id"], "agent::execute");
    assert_eq!(call["arguments"]["progress"], "a.txt\nb.txt\n");
    let result = &entry(&s, "e_t1_c1").unwrap()["message"];
    assert_eq!(result["role"], "function_result");
    assert_eq!(
        result["content"],
        json!([{"type": "text", "text": "a.txt\nb.txt\n"}])
    );
}

#[tokio::test]
async fn a_command_that_goes_quiet_shows_its_last_output() {
    use base64::Engine;
    let opened = json!({"sessionUpdate": "terminal_update", "terminalId": "c1", "command": "make", "cwd": "/tmp"});
    let call = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "title": "make", "kind": "execute",
        "status": "in_progress", "content": [{"type": "terminal", "terminalId": "c1"}], "rawInput": {"command": "make"}});
    let chunk = |text: &str| {
        let data = base64::engine::general_purpose::STANDARD.encode(text);
        json!({"sessionUpdate": "terminal_output_chunk", "terminalId": "c1", "data": data})
    };
    // The second chunk comes inside the rate limit, then the command says nothing more.
    let updates = [opened, call, chunk("step 1\n"), chunk("step 2\n")];
    let steps = json!([{"updates": updates, "then": "stall"}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the quiet command's last output on its card", || async {
        entry(&s, "e_t1_1_assistant").is_some_and(|e| {
            e["message"]["content"][0]["arguments"]["progress"] == "step 1\nstep 2\n"
        })
    })
    .await;
    cancel(&s, "t1").await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn a_later_turn_resumes_the_session_without_a_replay() {
    let run = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let s = boot(v2_steps(json!([{"updates": [msg("ok")]}])), wants_v2(), run).await;
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
    assert_eq!(run_turn(&s, "t2", json!({})).await["status"], "completed");
    let folder = s.folder.path().to_str().unwrap();
    assert_eq!(
        logged(&s, "session/resume"),
        [json!({"sessionId": "fake-1", "cwd": folder, "mcpServers": []})]
    );
    assert_eq!(logged(&s, "session/new").len(), 1);
    assert_eq!(logged(&s, "session/prompt")[1]["sessionId"], "fake-1");
    assert!(!s.methods().iter().any(|m| m == "session/load"));
}

fn notice(title: &str) -> Value {
    json!({"sessionUpdate": "notice", "severity": "warning", "title": title})
}

#[tokio::test]
async fn a_hooks_notice_in_a_turn_shows_its_reason_and_is_no_empty_turn() {
    let mut blocked = notice("UserPromptSubmit hook blocked the prompt");
    blocked["description"] = json!("policy");
    let s = boot(
        v2_steps(json!([{"updates": [blocked]}])),
        wants_v2(),
        fast_run(),
    )
    .await;
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    let line = entry(&s, "e_t1_agent_notice_1").expect("the notice");
    assert_eq!(line["custom"]["custom_type"], "notice");
    assert_eq!(
        line["custom"]["data"],
        json!({"reason": "agent_notice", "message": "UserPromptSubmit hook blocked the prompt: policy", "tone": "warn"})
    );
    assert!(entry(&s, "e_t1_empty").is_none(), "{:?}", ids(&s));
}

#[tokio::test]
async fn a_notice_before_the_resume_answer_is_written_and_an_empty_turn_still_says_so() {
    let run = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let s = boot(v2_steps(json!([{"updates": [msg("ok")]}])), wants_v2(), run).await;
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
    s.agent
        .rewrite(json!({"protocol": 2, "prompts": [{"updates": []}],
        "before": {"session/resume": [notice("Deprecated configuration")]}}));
    assert_eq!(run_turn(&s, "t2", json!({})).await["status"], "completed");
    let line = entry(&s, "e_t2_agent_notice_1").expect("the notice");
    assert_eq!(
        line["custom"]["data"],
        json!({"reason": "agent_notice", "message": "Deprecated configuration", "tone": "warn"})
    );
    assert!(entry(&s, "e_t2_empty").is_some(), "{:?}", ids(&s));
}

#[tokio::test]
async fn a_notice_while_the_session_opens_is_written_before_the_prompt() {
    let mut warning = notice("Configuration warning");
    warning["session"] = json!("fake-1");
    let script = json!({"protocol": 2, "prompts": [{"updates": [msg("ok")]}],
        "before": {"session/new": [warning]}});
    let s = boot(script, wants_v2(), fast_run()).await;
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    let ids = ids(&s);
    let at = |id: &str| ids.iter().position(|i| i == id);
    let notice = at("e_t1_before_agent_notice_1").expect("the notice");
    assert!(Some(notice) < at("e_t1_1_assistant"), "{ids:?}");
}

#[tokio::test]
async fn a_resumed_session_keeps_the_commands_of_the_resume_answer() {
    let run = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let steps = json!([{"updates": [msg("ok")]}]);
    let s = boot(v2_steps(steps.clone()), wants_v2(), run).await;
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
    let resumed = json!({"result": {"availableCommands": [{"name": "resumed", "description": "Resumed",
        "input": null, "type": "command"}]}});
    s.agent
        .rewrite(json!({"protocol": 2, "prompts": steps, "answers": {"session/resume": resumed}}));
    assert_eq!(run_turn(&s, "t2", json!({})).await["status"], "completed");
    assert_eq!(logged(&s, "session/resume").len(), 1);
    let commands = s.manager.cache("fake").await.unwrap().available_commands;
    assert_eq!(commands.unwrap()[0]["name"], "resumed");
}

#[tokio::test]
async fn traffic_after_the_idle_is_written_between_turns() {
    // A turn Codex starts on its own right after ours: running, text, idle.
    let later = [state("running"), msg("between"), {
        let mut idle = state("idle");
        idle["stopReason"] = json!("end_turn");
        idle
    }];
    let steps = json!([{"updates": [msg("first")], "later": later}]);
    let run = RunTimings {
        quiet: Duration::from_secs(30),
        ..fast_run()
    };
    let s = boot(v2_steps(steps), wants_v2(), run).await;
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    let first = &entry(&s, "e_t1_1_assistant").unwrap()["message"];
    assert_eq!(first["content"], json!([{"type": "text", "text": "first"}]));
    eventually("the later text between turns", || async {
        entry(&s, "e_t1_after_1_assistant").is_some()
    })
    .await;
    let between = &entry(&s, "e_t1_after_1_assistant").unwrap()["message"];
    assert_eq!(
        between["content"],
        json!([{"type": "text", "text": "between"}])
    );
}

const STEER: &str = "acp-fake::harness::steer";

fn says(text: &str) -> Value {
    json!({"role": "user", "content": [{"type": "text", "text": text}], "timestamp": 0})
}

/// What `acp-fake::harness::steer` answers for `message` sent while `turn` runs.
async fn steer(s: &Started, turn: &str, message: Value) -> Value {
    let payload = json!({"session_id": "s1", "turn_id": turn, "harness": "acp-fake",
        "message": message, "user_entry_id": "e_steered", "_caller_worker_id": "w"});
    s.host.invoke(STEER, payload).await.unwrap()
}

fn idle() -> Value {
    let mut idle = state("idle");
    idle["stopReason"] = json!("end_turn");
    idle
}

/// Waits for the turn's first reply text, which comes after its prompt's answer.
async fn first_reply(s: &Started) {
    eventually("the first reply", || async {
        entry(s, "e_t1_1_assistant").is_some()
    })
    .await;
}

fn completed_reports(s: &Started) -> usize {
    let reports = s.host.reports("s1").into_iter();
    reports.filter(|r| r["kind"] == "completed").count()
}

#[tokio::test]
async fn a_steer_mid_turn_reaches_the_agent_and_splits_the_reply_around_it() {
    let steps = json!([{"updates": [msg("before")], "steer": {"after": [msg("after")]}}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    assert_eq!(
        steer(&s, "t1", says("also this")).await,
        json!({"accepted": true})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        logged(&s, "session/prompt"),
        [
            json!({"sessionId": "fake-1", "prompt": [{"type": "text", "text": "hi"}]}),
            json!({"sessionId": "fake-1", "prompt": [{"type": "text", "text": "also this"}]}),
        ]
    );
    // The worker writes the person's message once; the echo is not a row.
    assert_eq!(
        ids(&s),
        ["e_t1_1_assistant", "e_steered", "e_t1_2_assistant"]
    );
    let steered = &entry(&s, "e_steered").unwrap()["message"];
    assert_eq!(steered["role"], "user");
    assert_eq!(
        steered["content"],
        json!([{"type": "text", "text": "also this"}])
    );
    let before = &entry(&s, "e_t1_1_assistant").unwrap()["message"];
    assert_eq!(
        before["content"],
        json!([{"type": "text", "text": "before"}])
    );
    assert_eq!(before["stop_reason"], "end");
    let after = &entry(&s, "e_t1_2_assistant").unwrap()["message"];
    assert_eq!(after["content"], json!([{"type": "text", "text": "after"}]));
    assert_eq!(after["stop_reason"], "end");
    assert_eq!(completed_reports(&s), 1);
}

#[tokio::test]
async fn a_steer_takes_what_was_said_aloud_beside_the_message() {
    let steps = json!([{"updates": [msg("before")], "steer": {"after": [msg("after")]}}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    let payload = json!({"session_id": "s1", "turn_id": "t1", "harness": "acp-fake",
        "message": says("also this"), "user_entry_id": "e_steered", "said": "[Said aloud here]"});
    let taken = s.host.invoke(STEER, payload).await.unwrap();
    assert_eq!(taken, json!({"accepted": true}));
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(
        logged(&s, "session/prompt")[1]["prompt"],
        json!([{"type": "text", "text": "also this"}, {"type": "text", "text": "[Said aloud here]"}])
    );
    let steered = &entry(&s, "e_steered").unwrap()["message"];
    assert_eq!(steered["content"], says("also this")["content"]);
}

#[tokio::test]
async fn a_steer_that_lands_after_an_idle_ends_the_turn_once_at_the_last_idle() {
    // Codex went idle as the steer left, then took it in: running, answer, idle.
    let steer_step = json!({"before": [idle(), state("running")], "after": [msg("after")]});
    // A frame after the idle, so the test knows the end was passed.
    let steps = json!([{"updates": [msg("before")], "steer": steer_step, "later": [msg("later")]}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    assert_eq!(
        steer(&s, "t1", says("also this")).await,
        json!({"accepted": true})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let after = &entry(&s, "e_t1_2_assistant").unwrap()["message"];
    assert_eq!(after["content"], json!([{"type": "text", "text": "after"}]));
    // Nothing but the later frame went between turns, and the turn ended once.
    eventually("the later frame between turns", || async {
        entry(&s, "e_t1_after_1_assistant").is_some()
    })
    .await;
    assert_eq!(
        ids(&s),
        [
            "e_t1_1_assistant",
            "e_steered",
            "e_t1_2_assistant",
            "e_t1_after_1_assistant"
        ]
    );
    assert_eq!(completed_reports(&s), 1);
}

#[tokio::test]
async fn a_steer_the_agent_answers_with_an_error_leaves_a_notice_and_the_turn_goes_on() {
    let lost = json!({"code": -32603, "message": "busy"});
    let steps =
        json!([{"updates": [msg("before")], "steer": {"error": lost, "after": [msg("after")]}}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    assert_eq!(
        steer(&s, "t1", says("also this")).await,
        json!({"accepted": true})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    let notice = entry(&s, "e_t1_steer_lost_1").expect("the lost-steer notice");
    assert_eq!(notice["custom"]["custom_type"], "notice");
    // The notice speaks about a row that is there.
    let at = |id: &str| ids(&s).iter().position(|i| i == id);
    assert!(at("e_steered").unwrap() < at("e_t1_steer_lost_1").unwrap());
    assert_eq!(
        notice["custom"]["data"],
        json!({"reason": "steer_lost", "tone": "warn",
               "message": "A message you sent while Fake worked did not reach it; send it again."})
    );
    let reply = &entry(&s, "e_t1_1_assistant").unwrap()["message"];
    assert_eq!(
        reply["content"],
        json!([{"type": "text", "text": "beforeafter"}])
    );
}

/// A refusal: `accepted` false, with a reason that contains `why`.
fn steer_refused(answer: &Value, why: &str) {
    assert_eq!(answer["accepted"], false, "{answer}");
    let reason = answer["reason"].as_str().unwrap_or_default();
    assert!(reason.contains(why), "{answer}");
}

#[tokio::test]
async fn a_steer_left_unanswered_by_an_agent_that_exits_is_told_once() {
    let held = json!({"code": -32603, "message": "never sent"});
    let steps = json!([{"updates": [msg("before")], "steer": {"error": held, "hold": true}, "then": "exit"}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    assert_eq!(
        steer(&s, "t1", says("also this")).await,
        json!({"accepted": true})
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "failed");
    let notices: Vec<String> = ids(&s)
        .into_iter()
        .filter(|id| id.contains("steer_lost"))
        .collect();
    assert_eq!(notices, ["e_t1_steer_lost_1"]);
}

#[tokio::test]
async fn a_steer_is_refused_without_ids_or_for_a_turn_that_does_not_run() {
    let s = boot(json!({"protocol": 2}), wants_v2(), fast_run()).await;
    let payload = json!({"session_id": "", "turn_id": "t1", "harness": "acp-fake",
        "message": says("x"), "_caller_worker_id": "w"});
    steer_refused(&s.host.invoke(STEER, payload).await.unwrap(), "ids");
    let payload = json!({"session_id": "s1", "turn_id": "t1", "harness": "acp-fake",
        "message": says("x"), "_caller_worker_id": "w"});
    steer_refused(&s.host.invoke(STEER, payload).await.unwrap(), "ids");
    steer_refused(&steer(&s, "t1", says("x")).await, "no turn");
}

#[tokio::test]
async fn a_steer_is_refused_for_a_message_it_cannot_carry() {
    let steps = json!([{"updates": [msg("before")], "then": "stall"}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    steer_refused(&steer(&s, "t1", says("  \n")).await, "empty");
    steer_refused(&steer(&s, "t1", says("/review")).await, "slash command");
    steer_refused(&steer(&s, "t1", says(" \n/compact")).await, "slash command");
    let file = json!({"role": "user", "timestamp": 0, "content": [
        {"type": "text", "text": "see this"},
        {"type": "file", "attachment_id": "a1", "name": "a.txt"},
    ]});
    steer_refused(&steer(&s, "t1", file).await, "file");
    // Another turn of the same chat.
    steer_refused(&steer(&s, "t2", says("x")).await, "no turn");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
}

#[tokio::test]
async fn a_steer_is_refused_while_a_change_of_the_chats_options_waits() {
    let steps = json!([{"updates": [msg("before")], "then": "stall"}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    let pick = json!({"session_id": "s1", "id": "mode", "value": "auto"});
    let options = |what: &str| format!("acp-fake::harness::options::{what}");
    s.host.invoke(&options("set"), pick.clone()).await.unwrap();
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    // The turn took the pick; a reset drops it, and waits for the next turn.
    let reset = json!({"session_id": "s1"});
    s.host.invoke(&options("reset"), reset).await.unwrap();
    let waits = "an option picked in the chat waits for the next turn";
    steer_refused(&steer(&s, "t1", says("also")).await, waits);
    s.host.invoke(&options("set"), pick).await.unwrap();
    steer_refused(&steer(&s, "t1", says("also")).await, waits);
    assert_eq!(logged(&s, "session/prompt").len(), 1);
}

#[tokio::test]
async fn a_steer_is_refused_while_a_card_is_open() {
    let options = json!([
        {"optionId": "allow_once", "name": "Yes", "kind": "allow_once"},
        {"optionId": "decline", "name": "No", "kind": "reject_once"},
    ]);
    let request = json!({"toolCall": {"toolCallId": "c1", "title": "ls"}, "options": options});
    let s = boot(
        v2_steps(json!([{"permission": request}])),
        wants_v2(),
        fast_run(),
    )
    .await;
    ask_open_echo(&s.host);
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the card is written", || async {
        entry(&s, "e_t1_q_t1_1").is_some()
    })
    .await;
    steer_refused(&steer(&s, "t1", says("also")).await, "question");
    let answer = json!({
        "session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1",
        "answers": [{"header": "Permission", "choice": "Yes"}],
        "dismissed": false, "_caller_worker_id": "w",
    });
    s.host
        .invoke("acp-fake::harness::answer", answer)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
}

#[tokio::test]
async fn a_steer_is_refused_before_the_turns_prompt_was_answered() {
    let s = boot(json!({"protocol": 2}), wants_v2(), fast_run()).await;
    s.agent
        .rewrite(json!({"protocol": 2, "answers": {"session/prompt": {"hang": true}}}));
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the prompt went out", || async {
        !logged(&s, "session/prompt").is_empty()
    })
    .await;
    steer_refused(&steer(&s, "t1", says("also")).await, "not taken");
    let payload = json!({"session_id": "s1", "turn_id": "t1", "_caller_worker_id": "w"});
    s.host
        .invoke("acp-fake::harness::cancel", payload)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
}

#[tokio::test]
async fn a_steer_is_refused_once_the_turn_was_asked_to_stop() {
    let script = json!({"protocol": 2, "ignore_cancel": true,
        "prompts": [{"updates": [msg("before")], "then": "stall"}]});
    let s = boot(script, wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    let payload = json!({"session_id": "s1", "turn_id": "t1", "_caller_worker_id": "w"});
    s.host
        .invoke("acp-fake::harness::cancel", payload)
        .await
        .unwrap();
    steer_refused(&steer(&s, "t1", says("also")).await, "stopping");
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
    assert!(entry(&s, "e_steered").is_none());
}

#[tokio::test]
async fn a_steer_is_refused_on_a_v1_connection() {
    // The agent answers the offer of 2 with 1: the turn runs on v1.
    let s = boot(json!({}), wants_v2(), fast_run()).await;
    s.agent
        .rewrite(json!({"prompts": [{"updates": [msg("before")], "then": "stall"}]}));
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    steer_refused(&steer(&s, "t1", says("also")).await, "version 1");
    let payload = json!({"session_id": "s1", "turn_id": "t1", "_caller_worker_id": "w"});
    s.host
        .invoke("acp-fake::harness::cancel", payload)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
}

#[tokio::test]
async fn a_steer_the_turn_drops_before_its_prompt_is_refused() {
    let s = boot(json!({"protocol": 2}), wants_v2(), fast_run()).await;
    s.agent
        .rewrite(json!({"protocol": 2, "answers": {"initialize": {"hang": true}}}));
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the agent was started", || async {
        s.methods().iter().any(|m| m == "initialize")
    })
    .await;
    steer_refused(&steer(&s, "t1", says("also")).await, "ended");
    let payload = json!({"session_id": "s1", "turn_id": "t1", "_caller_worker_id": "w"});
    s.host
        .invoke("acp-fake::harness::cancel", payload)
        .await
        .unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(logged(&s, "session/prompt").is_empty());
}

async fn describe_steer(s: &Started) -> Value {
    let described = s
        .host
        .invoke("acp-fake::harness::describe", json!({}))
        .await;
    described.unwrap()["capabilities"]["steer"].clone()
}

#[tokio::test]
async fn an_entry_that_wants_v2_registers_steer_and_describes_it() {
    let s = boot(json!({"protocol": 2}), wants_v2(), fast_run()).await;
    assert!(s.host.registered_ids().contains(&STEER.to_string()));
    let def = s.host.def(STEER).unwrap();
    assert_eq!(def.metadata, json!({"internal": true}));
    assert_eq!(describe_steer(&s).await, true);
}

#[tokio::test]
async fn an_entry_whose_agent_refused_v2_registers_steer_but_describes_none() {
    let s = boot(json!({}), wants_v2(), fast_run()).await;
    assert!(s.host.registered_ids().contains(&STEER.to_string()));
    assert_eq!(describe_steer(&s).await, false);
}

#[tokio::test]
async fn a_v1_entry_registers_no_steer_and_describes_none() {
    let s = boot(json!({"protocol": 2}), json!({}), fast_run()).await;
    assert!(!s.host.registered_ids().contains(&STEER.to_string()));
    assert_eq!(describe_steer(&s).await, false);
    let top = json!({"protocol_v2": false});
    let s = boot_with(json!({"protocol": 2}), wants_v2(), top, fast_run(), None).await;
    assert!(!s.host.registered_ids().contains(&STEER.to_string()));
    assert_eq!(describe_steer(&s).await, false);
}

async fn cancel(s: &Started, turn: &str) {
    let payload = json!({"session_id": "s1", "turn_id": turn, "_caller_worker_id": "w"});
    let cancelled = s.host.invoke("acp-fake::harness::cancel", payload).await;
    assert_eq!(cancelled.unwrap(), json!({"cancelling": true}));
}

#[tokio::test]
async fn a_steer_a_cancel_left_unanswered_is_told_once_and_its_late_answer_is_not_the_next_turns() {
    let lost = json!({"code": -32800, "message": "cancelled"});
    // An idle left from Codex's cancelled turn, read after the next prompt went out.
    let old = json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "fake-1", "update": idle()}});
    let steps = json!([
        {"updates": [msg("before")], "steer": {"error": lost, "hold": true}, "then": "stall"},
        {"raw": [old], "updates": [msg("next")]},
    ]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    assert_eq!(
        steer(&s, "t1", says("also this")).await,
        json!({"accepted": true})
    );
    cancel(&s, "t1").await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    // The steer's rejection comes first in the next turn, before its own frames.
    assert_eq!(run_turn(&s, "t2", json!({})).await["status"], "completed");
    let next = &entry(&s, "e_t2_1_assistant").expect("the reply")["message"];
    assert_eq!(next["content"], json!([{"type": "text", "text": "next"}]));
    let notices: Vec<String> = ids(&s)
        .into_iter()
        .filter(|id| id.contains("steer_lost"))
        .collect();
    assert_eq!(notices, ["e_t1_steer_lost_1"]);
}

#[tokio::test]
async fn a_turn_codex_ran_before_reading_the_prompt_does_not_end_a_local_command() {
    // Codex's own turn, written after our prompt went out and before Codex read it.
    let frame = |update: Value| {
        json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "fake-1", "update": update}})
    };
    let steps = json!([{"raw": [frame(state("running")), frame(idle())], "local": true,
        "updates": [msg("Plan mode is on.")]}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    let plan = json!({"message": says("/plan")});
    assert_eq!(run_turn(&s, "t1", plan).await["status"], "completed");
    let reply = &entry(&s, "e_t1_1_assistant").expect("the reply in the turn")["message"];
    assert_eq!(
        reply["content"],
        json!([{"type": "text", "text": "Plan mode is on."}])
    );
}

#[tokio::test]
async fn a_steer_sent_after_the_turn_ended_is_refused_at_once() {
    let steps = json!([{"updates": [msg("before")], "then": "stall"}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    // The stopped notice is slow to write: the turn has ended, its report not yet.
    s.host
        .delay_state("session::append", "", Duration::from_millis(2000), 1);
    cancel(&s, "t1").await;
    eventually("the stopped notice is being written", || async {
        entry(&s, "e_t1_stopped").is_some()
    })
    .await;
    // At once: a refusal on the wait's timeout says "in time" instead.
    steer_refused(&steer(&s, "t1", says("late")).await, "ended");
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
}

#[tokio::test]
async fn a_steer_is_refused_while_the_turn_runs_a_slash_command() {
    let steps = json!([{"local": true, "updates": [msg("Reviewing")], "then": "stall"}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    let review = json!({"message": says("/review")});
    s.turn("s1", "t1", review).await.unwrap();
    first_reply(&s).await;
    steer_refused(&steer(&s, "t1", says("also")).await, "runs a slash command");
    cancel(&s, "t1").await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
}

#[tokio::test]
async fn a_steer_is_refused_while_the_turn_runs_a_slash_command_after_blanks() {
    let steps = json!([{"local": true, "updates": [msg("Compacting")], "then": "stall"}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    s.turn("s1", "t1", json!({"message": says(" \n/compact")}))
        .await
        .unwrap();
    first_reply(&s).await;
    steer_refused(&steer(&s, "t1", says("also")).await, "runs a slash command");
    cancel(&s, "t1").await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert_eq!(logged(&s, "session/prompt").len(), 1);
}

#[tokio::test]
async fn an_agent_that_exits_while_a_v2_turn_stops_does_not_wait_out_the_cancel_grace() {
    let steps = json!([{"updates": [msg("before")], "then": "stall", "cancel_exit": 1}]);
    let run = RunTimings {
        cancel_grace: Duration::from_secs(60),
        ..fast_run()
    };
    let s = boot(v2_steps(steps), wants_v2(), run).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    first_reply(&s).await;
    let started = std::time::Instant::now();
    cancel(&s, "t1").await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_quiet_v2_agent_is_stopped_without_waiting_out_the_stop_grace() {
    let run = RunTimings {
        turn_idle: Some(Duration::from_millis(300)),
        stop_grace: Duration::from_secs(60),
        ..fast_run()
    };
    let s = boot(v2_steps(json!([{"then": "stall"}])), wants_v2(), run).await;
    let started = std::time::Instant::now();
    let completed = run_turn(&s, "t1", json!({})).await;
    assert_eq!(completed["error_kind"], "agent_stalled", "{completed}");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
}

const RENDER: &str = "harness::handoff::render";

fn ctx(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn owed(s: &Started) -> Value {
    let row = s.host.state_value(SESSION_SCOPE, "s1").unwrap_or_default();
    row["context_owed"].clone()
}

fn prompted(s: &Started) -> Vec<Value> {
    let prompts = logged(s, "session/prompt").into_iter();
    prompts.map(|p| p["prompt"].clone()).collect()
}

/// Starts t1 with the earlier messages and stops it once the agent has its prompt.
async fn stop_once_prompted(s: &Started) {
    s.host
        .answer(RENDER, json!({"text": "EARLIER", "omitted": null}));
    s.turn("s1", "t1", json!({})).await.unwrap();
    eventually("the prompt at the agent", || async {
        logged(s, "session/prompt").len() == 1
    })
    .await;
    cancel(s, "t1").await;
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
}

#[tokio::test]
async fn a_v2_stop_before_codex_takes_the_message_in_keeps_the_context_owed() {
    let cancelled = json!({"code": -32800, "message": "Request cancelled"});
    // Codex's two orders: the cancelled idle before the rejection, and after it.
    for after_idle in [true, false] {
        let steps = json!([
            {"reject": cancelled, "reject_after_idle": after_idle, "then": "stall"},
            {"updates": [msg("ok")]},
        ]);
        let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
        stop_once_prompted(&s).await;
        assert_eq!(owed(&s), true, "after_idle: {after_idle}");
        assert_eq!(run_turn(&s, "t2", json!({})).await["status"], "completed");
        assert_eq!(prompted(&s)[1], json!([ctx("EARLIER"), ctx("hi")]));
        eventually("nothing is owed", || async { owed(&s) == false }).await;
    }
}

#[tokio::test]
async fn a_stop_that_ends_on_an_idle_from_before_the_prompt_keeps_the_context_owed() {
    // An idle Codex wrote before it read the prompt, and no answer.
    let script = json!({"protocol": 2, "before": {"session/prompt": [idle()]},
        "answers": {"session/prompt": {"hang": true}}});
    let run = RunTimings {
        idle: Some(Duration::from_millis(300)),
        ..fast_run()
    };
    let s = boot(script, wants_v2(), run).await;
    stop_once_prompted(&s).await;
    assert_eq!(owed(&s), true);
    eventually("the idle stop", || async {
        s.manager.list().await.agents[0].live_sessions == 0
    })
    .await;
    s.agent.rewrite(v2_steps(json!([{"updates": [msg("ok")]}])));
    assert_eq!(run_turn(&s, "t2", json!({})).await["status"], "completed");
    assert_eq!(prompted(&s)[1], json!([ctx("EARLIER"), ctx("hi")]));
}

#[tokio::test]
async fn a_v2_agent_that_exits_right_after_its_idle_completes_the_turn() {
    use base64::Engine;
    // A PNG signature and the start of its header: enough to sniff.
    let png = base64::engine::general_purpose::STANDARD
        .encode(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01");
    let picture = json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "image", "mimeType": "image/png", "data": png}});
    let steps = json!([{"updates": [msg("done"), picture], "exit_after_end": 0}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    // The picture is still being prepared when the idle and the exit come.
    s.host
        .answer_with("session::put-attachment", |_| Err(SLOW.into()));
    let completed = run_turn(&s, "t1", json!({})).await;
    assert_eq!(completed["status"], "completed", "{completed}");
    assert!(completed.get("error_kind").is_none(), "{completed}");
    let reply = &entry(&s, "e_t1_1_assistant").unwrap()["message"];
    assert_eq!(reply["stop_reason"], "end", "{reply}");
    assert_eq!(reply["content"][0], json!({"type": "text", "text": "done"}));
    assert_eq!(reply["content"][1]["type"], "image", "{reply}");
    let text = Value::Array(s.host.transcript("s1")).to_string();
    assert!(!text.contains("exited"), "{text}");
}

#[cfg(unix)]
async fn commands_agent(script: Value, run: RunTimings) -> (Started, Scripted, tempfile::TempDir) {
    use acp_client::agent_path::PathSources;
    use acp_client::builtin::Builtin;
    use acp_client::manager::ManagerOptions;
    const TABLE: &[Builtin] = &[Builtin {
        key: "commands",
        name: "Commands",
        command: "fake-commands",
        args: &[],
        fallback: None,
        iii_cli_env: &[],
        protocol: 2,
        moves_sessions: false,
        continues_commands: true,
        account_family: None,
        asks_in: &[],
    }];
    let agent = Scripted::new(script);
    let path = tempfile::tempdir().unwrap();
    agent.wrapper(path.path(), "fake-commands");
    let options = ManagerOptions {
        builtins: TABLE,
        paths: PathSources {
            worker: Some(path.path().to_str().unwrap().to_string()),
            ..PathSources::default()
        },
        ..support::options(run, None)
    };
    let s = support::boot_with_options(json!({}), json!({}), json!({}), options).await;
    eventually("command agent's probe ended", || async {
        s.manager.cache("commands").await.is_some()
    })
    .await;
    (s, agent, path)
}

#[cfg(unix)]
async fn run_command_turn(s: &Started, turn: &str, extra: Value) -> Value {
    s.turn_for("commands", "s1", turn, extra).await.unwrap();
    s.completed("s1", turn).await
}

/// Codex's frames for the command `c1`, which goes on after the turn.
fn left_running() -> Vec<Value> {
    vec![
        json!({"sessionUpdate": "terminal_update", "terminalId": "c1", "command": "make", "cwd": "/tmp"}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "name": "exec_command",
            "kind": "execute", "title": "make", "status": "in_progress",
            "content": [{"type": "terminal", "terminalId": "c1"}], "rawInput": {"command": "make"}}),
        msg("It runs in the background."),
    ]
}

fn command_ends() -> Vec<Value> {
    vec![
        // "the last line\r\n"
        json!({"sessionUpdate": "terminal_output_chunk", "terminalId": "c1", "data": "dGhlIGxhc3QgbGluZQ0K"}),
        json!({"sessionUpdate": "terminal_update", "terminalId": "c1",
            "exitStatus": {"exitCode": 3, "signal": null}}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "name": "exec_command", "status": "failed"}),
    ]
}

fn sends(s: &Started) -> Vec<Value> {
    let calls = s.host.calls().into_iter();
    let sends = calls.filter(|(id, _)| id == "harness::send");
    sends.map(|(_, payload)| payload).collect()
}

#[cfg(unix)]
#[tokio::test]
async fn the_chat_goes_on_when_a_command_it_left_running_ends() {
    let steps = json!([{"updates": left_running(), "later_delay_ms": 300, "later": command_ends()},
        {"updates": [msg("It failed.")]}]);
    // The process outlives its idle time while the command runs.
    let run = RunTimings {
        idle: Some(Duration::from_millis(100)),
        ..fast_run()
    };
    let (s, agent, _path) = commands_agent(v2_steps(steps), run).await;
    assert_eq!(
        run_command_turn(&s, "t1", json!({})).await["status"],
        "completed"
    );
    eventually("the chat goes on", || async { !sends(&s).is_empty() }).await;
    let sent = sends(&s);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["session_id"], "s1");
    assert_eq!(sent[0]["harness"], "acp-commands");
    // The prefix stays: such a notice is known by it.
    assert!(
        sent[0]["idempotency_key"]
            .as_str()
            .unwrap()
            .starts_with("acp_background_")
    );
    assert_eq!(sent[0]["options"]["require_existing_session"], true);
    let message = &sent[0]["message"];
    assert_eq!(message["role"], "custom");
    let text = message["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("`make` failed with exit code 3."), "{text}");
    let of = &message["details"]["background"];
    assert_eq!(
        (&of["turn_id"], &of["command_id"]),
        (&json!("t1"), &json!("c1"))
    );
    assert_eq!(of["command_ids"], json!(["c1"]));
    // The output is only in the file it names.
    assert!(!message.to_string().contains("the last line"), "{message}");
    let path = text
        .split("Its output is in ")
        .nth(1)
        .unwrap()
        .lines()
        .next()
        .unwrap();
    let output = std::fs::read_to_string(path).unwrap();
    assert!(output.contains("the last line"), "{output}");
    // Its card gets its own result, not one that says there was none.
    let shown = s.host.transcript("s1");
    let about = |entry: &&Value| entry["message"]["function_call_id"] == "c1";
    let results: Vec<String> = shown.iter().filter(about).map(Value::to_string).collect();
    assert_eq!(results.len(), 1, "{shown:?}");
    assert!(results[0].contains("exit code 3"), "{results:?}");
    // The turn the harness starts for it carries the words to the agent.
    let turn = json!({"message": message});
    assert_eq!(
        run_command_turn(&s, "t2", turn).await["status"],
        "completed"
    );
    let log = agent.log();
    let prompts: Vec<&Value> = (log.iter())
        .filter(|frame| frame["method"] == "session/prompt")
        .collect();
    let last = prompts.last().unwrap().to_string();
    assert!(last.contains("Its output is in"), "{last}");
}

/// Prevents: a chat that goes on by itself after the person pressed Stop.
#[cfg(unix)]
#[tokio::test]
async fn a_stopped_chat_does_not_go_on_when_its_command_ends() {
    let steps = json!([{"updates": left_running(), "then": "stall",
        "later_delay_ms": 300, "later": command_ends()}]);
    let (s, _agent, _path) = commands_agent(v2_steps(steps), fast_run()).await;
    s.turn_for("commands", "s1", "t1", json!({})).await.unwrap();
    eventually("the command shows", || async {
        let shown = s.host.transcript("s1");
        shown
            .iter()
            .any(|e| e.to_string().contains("in the background"))
    })
    .await;
    let stop = json!({"session_id": "s1", "turn_id": "t1", "harness": "acp-commands"});
    let id = "acp-commands::harness::cancel";
    s.host.invoke(id, stop).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
    // Longer than the command's end and the second it waits for others.
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert_eq!(sends(&s), Vec::<Value>::new());
}

/// Prevents: a command that goes on after Stop. Codex ends its turn there and
/// not the command, which its adapter reports as failed.
#[cfg(unix)]
#[tokio::test]
async fn a_stop_ends_a_command_that_is_reported_as_failed_there() {
    let failed =
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "failed"});
    for (before, ends) in [(vec![], true), (command_ends(), false)] {
        let mut updates = left_running();
        updates.extend(before);
        updates.push(msg("And that's all."));
        let at_cancel = if ends { json!([failed]) } else { json!([]) };
        let steps = json!([{"updates": updates, "then": "stall", "at_cancel": at_cancel},
            {"updates": [msg("Next.")]}]);
        let run = RunTimings {
            idle: Some(Duration::from_secs(60)),
            ..fast_run()
        };
        let (s, agent, _path) = commands_agent(v2_steps(steps), run).await;
        s.turn_for("commands", "s1", "t1", json!({})).await.unwrap();
        eventually("the command shows", || async {
            let shown = s.host.transcript("s1");
            shown.iter().any(|e| e.to_string().contains("that's all"))
        })
        .await;
        let started = |method: &str| agent.log().iter().filter(|f| f["method"] == method).count();
        // The worker's first look at the agent counts here too.
        let (before, opened) = (started("initialize"), started("session/new"));
        let stop = json!({"session_id": "s1", "turn_id": "t1", "harness": "acp-commands"});
        let id = "acp-commands::harness::cancel";
        s.host.invoke(id, stop).await.unwrap();
        assert_eq!(s.completed("s1", "t1").await["status"], "cancelled");
        // The next message goes on with the conversation, in a new process.
        if ends {
            agent.rewrite(v2_steps(json!([{"updates": [msg("Next.")]}])));
        }
        let next = run_command_turn(&s, "t2", json!({})).await;
        assert_eq!(next["status"], "completed");
        let anew = usize::from(ends);
        assert_eq!(started("initialize"), before + anew);
        assert_eq!(started("session/resume"), anew);
        assert_eq!(started("session/new"), opened);
    }
}

/// Speaking ACP v2 alone does not opt an agent into completion notices.
#[tokio::test]
async fn other_v2_agents_do_not_get_an_extra_turn_after_a_command() {
    let steps = json!([{"updates": left_running(), "later_delay_ms": 100,
        "later": command_ends()}]);
    let s = boot(v2_steps(steps), wants_v2(), fast_run()).await;
    assert_eq!(run_turn(&s, "t1", json!({})).await["status"], "completed");
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    assert!(sends(&s).is_empty());
}

/// Prevents: a chat that goes on after Stop, because the notice of a command
/// did not reach the harness at first and is sent again.
#[cfg(unix)]
#[tokio::test]
async fn a_stop_ends_the_tries_to_go_on_with_the_chat() {
    for stop in [true, false] {
        let steps = json!([{"updates": left_running(), "later_delay_ms": 100, "later": command_ends()},
            {"updates": [msg("At work.")], "then": "stall"}]);
        let (s, _agent, _path) = commands_agent(v2_steps(steps), fast_run()).await;
        // Away for the first try, as while it is updated.
        let tries = std::sync::atomic::AtomicU32::new(0);
        s.host.answer_with("harness::send", move |_| {
            match tries.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                0 => Err("timeout".into()),
                _ => Ok(json!({"accepted": true})),
            }
        });
        run_command_turn(&s, "t1", json!({})).await;
        eventually("the first try", || async { !sends(&s).is_empty() }).await;
        if stop {
            s.turn_for("commands", "s1", "t2", json!({})).await.unwrap();
            eventually("the next turn works", || async {
                let shown = s.host.transcript("s1");
                shown.iter().any(|e| e.to_string().contains("At work."))
            })
            .await;
            let stop = json!({"session_id": "s1", "turn_id": "t2", "harness": "acp-commands"});
            let id = "acp-commands::harness::cancel";
            s.host.invoke(id, stop).await.unwrap();
            assert_eq!(s.completed("s1", "t2").await["status"], "cancelled");
        }
        // Longer than the wait before the second try.
        tokio::time::sleep(Duration::from_millis(2_500)).await;
        let sent = sends(&s);
        assert_eq!(sent.len(), if stop { 1 } else { 2 }, "{sent:?}");
        assert_eq!(
            sent.first().unwrap()["idempotency_key"],
            sent.last().unwrap()["idempotency_key"]
        );
    }
}

/// Prevents: a command whose end nobody hears of, because the agent exited
/// right after it.
#[cfg(unix)]
#[tokio::test]
async fn a_command_that_ended_before_the_agent_exited_is_still_told() {
    let steps = json!([{"updates": left_running(), "later_delay_ms": 100,
        "later": command_ends(), "exit_after_later": 1}]);
    let (s, _agent, _path) = commands_agent(v2_steps(steps), fast_run()).await;
    run_command_turn(&s, "t1", json!({})).await;
    eventually("the chat goes on", || async { !sends(&s).is_empty() }).await;
    let sent = sends(&s);
    assert_eq!(sent.len(), 1, "{sent:?}");
    let text = sent[0]["message"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("`make` failed with exit code 3."), "{text}");
}

/// Prevents: a chat that goes on after Stop, because a command had ended just
/// before and its notice was not out yet.
#[cfg(unix)]
#[tokio::test]
async fn a_stop_right_after_a_command_ended_keeps_the_chat_from_going_on() {
    let steps =
        json!([{"updates": left_running(), "later_delay_ms": 100, "later": command_ends()}]);
    let (s, _agent, _path) = commands_agent(v2_steps(steps), fast_run()).await;
    run_command_turn(&s, "t1", json!({})).await;
    eventually("the command ended", || async {
        let shown = s.host.transcript("s1");
        shown.iter().any(|e| e.to_string().contains("exit code 3"))
    })
    .await;
    assert_eq!(sends(&s), Vec::<Value>::new());
    let stop = json!({"session_id": "s1", "turn_id": "t1", "harness": "acp-commands"});
    let id = "acp-commands::harness::cancel";
    s.host.invoke(id, stop).await.unwrap();
    // Longer than the second it waits for others.
    tokio::time::sleep(Duration::from_millis(2_000)).await;
    assert_eq!(sends(&s), Vec::<Value>::new());
}
