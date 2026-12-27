#![cfg(all(unix, feature = "test-fixtures"))]
//! A chat of the built-in Codex through its own app server, from the turn to
//! the transcript, and the ways back to the adapter. Both programs are the
//! fake agent: one plays the adapter, the other the app server.

mod support;

use std::path::Path;
use std::sync::Arc;

use acp_client::agent_path::PathSources;
use acp_client::builtin::Builtin;
use acp_client::config::RawConfig;
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::runtime::SESSION_SCOPE;
use serde_json::{Value, json};
use support::fake_agent::Scripted;
use support::{FakeHost, eventually, fast_run};
use tempfile::TempDir;

const THREAD: &str = "made-up-thread";

const TABLE: &[Builtin] = &[Builtin {
    key: "found",
    name: "Found CLI",
    command: "fake-adapter",
    args: &[],
    fallback: None,
    iii_cli_env: &[],
    protocol: 1,
    moves_sessions: true,
    account_family: None,
    asks_in: &[],
    app_server: Some("fake-codex"),
}];

/// An adapter that says `adapter` and can open an old session.
fn adapter() -> Value {
    let says = json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "adapter"}});
    let hello = json!({"protocolVersion": 1, "agentCapabilities": {"loadSession": true}});
    json!({"prompts": [{"updates": [says]}], "answers": {"initialize": {"result": hello}}})
}

/// A Codex of this version whose app server says `direct` in each turn.
fn app_server(version: &str) -> Value {
    let opened = json!({"thread": {"id": THREAD}, "model": "big"});
    let answers = [
        (
            "initialize",
            json!({"userAgent": format!("iii/{version} (Linux)")}),
        ),
        (
            "account/read",
            json!({"account": null, "requiresOpenaiAuth": false}),
        ),
        ("config/read", json!({"config": {}})),
        ("permissionProfile/list", json!({"data": []})),
        ("configRequirements/read", json!({"requirements": null})),
        (
            "model/list",
            json!({"data": [{"model": "big", "displayName": "Big"}]}),
        ),
        ("thread/start", opened.clone()),
        ("thread/resume", opened),
        ("turn/start", json!({"turn": {"id": "t"}})),
    ];
    let answers = answers.map(|(method, result)| (method.to_string(), json!({ "result": result })));
    let told = |method: &str, params: Value| {
        let mut params = params;
        params["threadId"] = json!(THREAD);
        json!({"jsonrpc": "2.0", "method": method, "params": params})
    };
    let after = [
        told(
            "item/agentMessage/delta",
            json!({"itemId": "m", "delta": "direct"}),
        ),
        told(
            "turn/completed",
            json!({"turn": {"id": "t", "status": "completed"}}),
        ),
    ];
    json!({"answers": serde_json::Map::from_iter(answers), "after": {"turn/start": after}})
}

struct Lab {
    host: Arc<FakeHost>,
    manager: Arc<Manager>,
    adapter: Scripted,
    codex: Scripted,
    bin: TempDir,
    folder: TempDir,
}

fn sent(agent: &Scripted, method: &str) -> Vec<Value> {
    let log = agent.log().into_iter().filter(|f| f["method"] == method);
    log.map(|frame| frame["params"].clone()).collect()
}

impl Lab {
    async fn new(codex: Option<Value>) -> Lab {
        let bin = tempfile::tempdir().unwrap();
        let adapter = Scripted::new(adapter());
        adapter.wrapper(bin.path(), "fake-adapter");
        let installed = codex.is_some();
        let codex = Scripted::new(codex.unwrap_or_default());
        if installed {
            codex.wrapper(bin.path(), "fake-codex");
        }
        let host = FakeHost::new();
        let options = ManagerOptions {
            builtins: TABLE,
            paths: PathSources {
                worker: Some(bin.path().to_str().unwrap().to_string()),
                ..PathSources::default()
            },
            ..support::options(fast_run(), None)
        };
        let lab = Lab {
            manager: Manager::new(host.clone(), options),
            host,
            adapter,
            codex,
            bin,
            folder: tempfile::tempdir().unwrap(),
        };
        lab.set(true).await;
        eventually("the adapter was probed", || async {
            lab.manager.cache("found").await.is_some()
        })
        .await;
        lab
    }

    async fn set(&self, on: bool) {
        let raw = json!({"agents": {}, "codex_app_server": on});
        let raw = RawConfig::from_value(&raw);
        self.manager.apply_config(raw).await;
    }

    /// Runs a turn to its end and gives what the agent said in it.
    async fn says(&self, turn: &str) -> String {
        let folder: &Path = self.folder.path();
        let message =
            json!({"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 0});
        let payload = json!({"session_id": "s1", "turn_id": turn, "harness": "acp-found",
            "message": message, "user_entry_id": format!("e_{turn}_user"), "cwd": folder});
        let function = "acp-found::harness::turn";
        self.host.invoke(function, payload).await.unwrap();
        let ended = || {
            let reports = self.host.reports("s1").into_iter();
            let mut ended = reports.filter(|r| r["turn_id"] == turn && r["kind"] == "completed");
            ended.next()
        };
        eventually(&format!("turn {turn} ended"), || async {
            ended().is_some()
        })
        .await;
        assert_eq!(ended().unwrap()["status"], "completed", "{:?}", ended());
        let entries = self.host.transcript("s1").into_iter();
        let own = format!("e_{turn}_");
        let own = entries.filter(|e| e["id"].as_str().is_some_and(|id| id.starts_with(&own)));
        let own: Vec<String> = own.map(|entry| entry.to_string()).collect();
        let said = |text: &&str| {
            own.iter()
                .any(|entry| entry.contains(&format!("\"{text}\"")))
        };
        let said: Vec<&str> = ["adapter", "direct"].into_iter().filter(said).collect();
        said.join(" and ")
    }

    /// The agent session of the chat, by the row the worker keeps.
    fn session(&self) -> Value {
        self.host.state_value(SESSION_SCOPE, "s1").unwrap()["acp_session_id"].clone()
    }
}

#[tokio::test]
async fn a_chat_runs_through_the_app_server_and_back_through_the_adapter() {
    let lab = Lab::new(Some(app_server("0.179.0"))).await;
    assert_eq!(lab.says("t1").await, "direct");
    assert_eq!(lab.says("t2").await, "direct");
    assert_eq!(lab.session(), THREAD);
    // One process and one thread for both, opened read-only.
    let opened = sent(&lab.codex, "thread/start");
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["sandbox"], "read-only");
    assert_eq!(sent(&lab.codex, "turn/start").len(), 2);
    assert!(sent(&lab.adapter, "session/prompt").is_empty());
    // The sign-in and the lists are still the adapter's.
    let caps = lab.manager.cache("found").await.unwrap().caps;
    assert!(caps.load_session && !caps.system_prompt);

    // Switched off, the same thread goes on through the adapter.
    lab.set(false).await;
    assert_eq!(lab.says("t3").await, "adapter");
    assert_eq!(sent(&lab.adapter, "session/load")[0]["sessionId"], THREAD);
    assert_eq!(lab.session(), THREAD);
    // And on again, back here.
    lab.set(true).await;
    assert_eq!(lab.says("t4").await, "direct");
    assert_eq!(sent(&lab.codex, "thread/resume")[0]["threadId"], THREAD);
}

/// Prevents: a chat that fails because the installed Codex is missing or old,
/// while the adapter brings one of its own.
#[tokio::test]
async fn without_a_codex_that_has_it_the_adapter_runs_the_turn() {
    // One that knows no app server ends at once.
    let broken = json!({"answers": {"initialize": {"exit": 2}}});
    for codex in [None, Some(app_server("0.100.0")), Some(broken)] {
        let lab = Lab::new(codex).await;
        assert_eq!(lab.says("t1").await, "adapter");
        assert_eq!(lab.says("t2").await, "adapter");
        assert!(sent(&lab.codex, "thread/start").is_empty());
        assert_eq!(sent(&lab.adapter, "session/prompt").len(), 2);
    }
    // One that is there and may not be run.
    let lab = Lab::new(None).await;
    std::fs::write(lab.bin.path().join("fake-codex"), "no program").unwrap();
    assert_eq!(lab.says("t1").await, "adapter");
}
