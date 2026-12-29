#![cfg(all(feature = "test-fixtures", unix))]
//! Handshakes and continuing the same conversation on either side of pi_rpc.

mod support;

use acp_client::config::RawConfig;
use acp_client::runtime::SESSION_SCOPE;
use serde_json::{Value, json};
use support::fake_agent::Scripted;
use support::pi_rpc::{idle, start};
use support::{Started, eventually, fast_run};

fn script() -> Value {
    json!({"prints": {"--version": "1.12.0"}, "pi": {
        "get_state": {"data": {"sessionId": "fake-1", "sessionFile": "/a.jsonl", "messageCount": 2,
            "isStreaming": false, "isCompacting": false, "pendingMessageCount": 0}},
        "get_available_models": {"data": {"models": [{"provider": "local", "id": "test"}]}},
        "prompt": {"after": [{"type": "agent_settled"}]}
    }})
}

async fn both(script: Value) -> (Started, Scripted) {
    let pi = Scripted::new(script);
    let adapter = Scripted::new(json!({"answers":{"session/list":{"result":{"sessions":[]}}}}));
    pi.wrapper(pi.dir.path(), "pi");
    adapter.wrapper(pi.dir.path(), "pi-acp");
    let mut run = fast_run();
    run.idle = Some(std::time::Duration::from_millis(300));
    let mut options = support::options(run, None);
    options.paths.worker = Some(pi.dir.path().display().to_string());
    (start(pi, options).await, adapter)
}

async fn turn(s: &Started, name: &str) {
    s.turn_for("pi", "s", name, json!({})).await.unwrap();
    let end = s.completed("s", name).await;
    assert_eq!(end["status"], "completed", "{end}");
}

/// pi-acp gives the worker pi's own session id. Either route can reopen it.
#[tokio::test]
async fn a_switch_in_either_direction_keeps_the_same_session() {
    let (s, adapter) = both(script()).await;
    for (name, on) in [("a", false), ("b", true), ("c", false)] {
        let raw = RawConfig::from_value(&json!({"pi_rpc": on, "login_shell_path": false}));
        s.manager.apply_config(raw).await;
        eventually("the probe finished", || async {
            s.manager
                .cache("pi")
                .await
                .is_some_and(|cache| cache.direct == on)
        })
        .await;
        turn(&s, name).await;
        assert_eq!(
            s.host.state_value(SESSION_SCOPE, "s").unwrap()["acp_session_id"],
            "fake-1"
        );
    }
    assert!(
        s.log()
            .iter()
            .any(|f| f["args"][2] == "--session-id" && f["args"][3] == "fake-1")
    );
    assert!(
        adapter
            .log()
            .iter()
            .any(|f| f["method"] == "session/resume" && f["params"]["sessionId"] == "fake-1")
    );
    assert!(
        !json!(s.host.transcript("s"))
            .to_string()
            .contains("no_resume")
    );
    s.manager.shutdown().await;
}

/// --session-id creates an empty conversation for a missing file. The chat
/// must say so once, and send the earlier messages as text.
#[tokio::test]
async fn an_empty_session_is_not_a_resume() {
    let mut pi = script();
    pi["pi"]["get_state"]["data"]["messageCount"] = json!(0);
    let (s, _adapter) = both(pi).await;
    turn(&s, "a").await;
    idle(&s).await;
    s.host.answer(
        "harness::handoff::render",
        json!({"text":"EARLIER","omitted":null}),
    );
    turn(&s, "b").await;
    let shown = s.host.transcript("s");
    assert_eq!(
        shown
            .iter()
            .filter(|e| e["custom"]["data"]["reason"] == "no_resume")
            .count(),
        1
    );
    assert!(
        json!(shown)
            .to_string()
            .contains("earlier messages as text")
    );
    assert!(
        s.log()
            .iter()
            .any(|f| f["type"] == "prompt" && f["message"].as_str().unwrap().contains("EARLIER"))
    );
    s.manager.shutdown().await;
}

/// Agreeing to ACP v2 and only then rejecting pi would lose the turn.
#[tokio::test]
async fn an_old_or_incomplete_pi_falls_back_before_opening_a_session() {
    let mut old = script();
    old["prints"]["--version"] = json!("0.84.0");
    let mut incomplete = script();
    incomplete["pi"]["get_state"]["data"] = json!({});
    for pi in [old, incomplete] {
        let (s, adapter) = both(pi).await;
        assert!(!s.manager.cache("pi").await.unwrap().direct);
        turn(&s, "a").await;
        assert!(
            adapter
                .log()
                .iter()
                .any(|f| f["method"] == "session/prompt")
        );
        assert!(
            !s.agent
                .log()
                .iter()
                .any(|f| f["type"] == "get_available_models")
        );
        s.manager.shutdown().await;
    }
}

/// Import still works with an installed adapter, even though the direct
/// connection doesn't advertise a way to list or replay other sessions.
#[tokio::test]
async fn the_installed_adapter_can_still_list_sessions_for_import() {
    let (s, adapter) = both(script()).await;
    let list = s
        .host
        .invoke("acp-pi::harness::sessions", json!({}))
        .await
        .unwrap();
    assert_eq!(list["status"], "ok", "{list}");
    assert!(adapter.log().iter().any(|f| f["method"] == "session/list"));
    assert!(s.manager.cache("pi").await.unwrap().direct);
    s.manager.shutdown().await;
}
