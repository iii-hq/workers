#![cfg(all(feature = "test-fixtures", unix))]
//! The fake agent as pi, with neither pi-acp nor npx on its PATH.

mod support;

use std::time::Duration;

use acp_client::cache::ProbeStatus;
use acp_client::config::RawConfig;
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::runtime::SESSION_SCOPE;
use serde_json::{Value, json};
use support::fake_agent::Scripted;
use support::pi_rpc::{idle, only_pi, start, steer, stop, words};
use support::{Started, eventually, fast_run};

const SESSION: &str = "fake-1";

fn state() -> Value {
    json!({"data": {"sessionFile": "/made up/session.jsonl", "sessionId": SESSION, "messageCount": 2, "isStreaming": false, "isCompacting": false,
        "pendingMessageCount": 0, "thinkingLevel": "low", "model": model("one")}})
}

fn model(id: &str) -> Value {
    json!({"id": id, "name": id, "provider": "local/test", "reasoning": true, "contextWindow": 8192})
}

fn text(delta: &str) -> Value {
    json!({"type": "message_update", "assistantMessageEvent": {"type": "text_delta", "delta": delta}})
}

fn script() -> Value {
    json!({"prints": {"--version": "1.12.0"}, "pi": {
        "get_state": state(),
        "get_available_models": {"data": {"models": [model("one"),model("two")]}},
        "get_commands": {"data": {"commands": [{"name": "review"}]}},
        "prompt": {"after": [text("from pi"), {"type": "agent_settled"}]},
        "abort": {"after": [{"type": "agent_settled", "aborted": true}]}
    }})
}

fn options(agent: &Scripted) -> ManagerOptions {
    let mut run = fast_run();
    run.idle = Some(Duration::from_millis(300));
    let mut options = support::options(run, None);
    options.paths.worker = Some(agent.dir.path().display().to_string());
    only_pi(options)
}

async fn boot(script: Value) -> Started {
    let agent = Scripted::new(script);
    agent.wrapper(agent.dir.path(), "pi");
    let options = options(&agent);
    start(agent, options).await
}

async fn send(s: &Started, turn: &str, extra: Value) {
    s.turn_for("pi", "s", turn, extra).await.unwrap();
}

fn sent(s: &Started, kind: &str) -> Vec<Value> {
    s.log().into_iter().filter(|f| f["type"] == kind).collect()
}

fn transcript(s: &Started) -> String {
    json!(s.host.transcript("s")).to_string()
}

/// The probe must never set a default, start a terminal, or download an adapter.
#[tokio::test]
async fn a_probe_reads_the_models_offline_and_keeps_terminal_login() {
    let s = boot(script()).await;
    let log = s.agent.log();
    assert_eq!(
        log[0]["args"],
        json!(["--mode", "rpc", "--offline", "--no-session"])
    );
    assert!(
        !log.iter()
            .any(|f| matches!(f["type"].as_str(), Some("set_model" | "set_thinking_level")))
    );
    let cache = s.manager.cache("pi").await.unwrap();
    assert_eq!(cache.status, ProbeStatus::Ready);
    assert!(
        cache
            .available_commands
            .as_ref()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "review")
    );
    let desc = s
        .host
        .invoke("acp-pi::harness::describe", json!({}))
        .await
        .unwrap();
    for cap in ["steer", "model", "effort", "compact"] {
        assert_eq!(desc["capabilities"][cap], true, "{desc}");
    }
    let models = s
        .host
        .invoke("acp-pi::harness::models", json!({}))
        .await
        .unwrap();
    assert_eq!(
        models["models"][1]["option_descriptors"][0]["id"], "effort",
        "{models}"
    );
    let mut signed_out = script();
    signed_out["pi"]["get_available_models"]["data"]["models"] = json!([]);
    let s = boot(signed_out).await;
    let row = &s.manager.list().await.agents[0];
    assert_eq!(row.state, "sign_in");
    assert!(row.can_sign_in);
    assert!(row.detail.as_deref().unwrap().contains("/login"));
}

/// On a model change pi resets thinking. The person's pick must go second.
#[tokio::test]
async fn a_turn_shows_the_text_once_and_waits_until_pi_is_idle() {
    let mut script = script();
    let mut changed = state();
    changed["data"]["model"] = model("two");
    let mut picked = changed.clone();
    picked["data"]["thinkingLevel"] = json!("high");
    let mut busy = picked.clone();
    busy["data"]["isCompacting"] = json!(true);
    busy["after"] = json!([text(" after compaction")]);
    script["pi"]["get_state"] = json!([state(), state(), changed, picked, busy, picked]);
    script["pi"]["prompt"] = json!({"after": [
        {"type": "message_update", "assistantMessageEvent": {"type": "thinking_delta", "delta": "an idea", "contentIndex": 1}},
        text("first words"),
        {"type": "message_end", "message": {"role": "assistant", "content": [{"type": "text", "text": "first words"}],
            "usage": {"input": 40, "output": 2, "totalTokens": 42, "cost": {"total": 0.25}}}},
        {"type": "tool_execution_start", "toolName": "edit", "toolCallId": "edit1", "args": {"path": "x.rs"}},
        {"type": "tool_execution_update", "toolCallId": "edit1", "partialResult": {"content": [{"type": "text", "text": "old output"}]}},
        {"type": "tool_execution_end", "toolCallId": "edit1", "result": {"details": {"diff": "-one\n+two"}, "content": [{"type": "text", "text": "new output"}]}},
        {"type": "agent_end"}, {"type": "agent_settled"}]});
    let s = boot(script).await;
    send(
        &s,
        "one",
        json!({"model": "local/test/two", "reasoning_effort": "high"}),
    )
    .await;
    let report = s.completed("s", "one").await;
    assert_eq!(report["status"], "completed", "{report} {:?}", s.log());
    assert_eq!(report["context"], json!({"used": 42, "size": 8192}));
    let shown = transcript(&s);
    assert_eq!(shown.matches("first words").count(), 1, "{shown}");
    for part in [
        "an idea",
        "new output",
        "+two",
        "after compaction",
        "42 tokens",
        "USD 0.25",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    assert_eq!(sent(&s, "set_model")[0]["provider"], "local/test");
    assert_eq!(sent(&s, "set_thinking_level")[0]["level"], "high");
    let args = &s.log()[0]["args"];
    assert_eq!(args[2], "--extension");
    assert!(
        s.agent
            .envs()
            .iter()
            .any(|env| args[3] == env["III_PI_ASKS"])
    );
}

/// Stop must drain pi's own queue before abort, even with a message waiting in it.
#[tokio::test]
async fn a_running_turn_takes_a_steer_and_stop_clears_the_queue_first() {
    let mut script = script();
    script["pi"]["prompt"] =
        json!([{"after": [text("working")]}, {"data": {"disposition": "queued"}}]);
    script["pi"]["clear_queue"] =
        json!({"data":{"steering":["change direction"],"followUp":["then review"]}});
    let s = boot(script).await;
    let config = json!({"pi_rpc":true,"protocol_v2":false,"login_shell_path":false});
    s.manager.apply_config(RawConfig::from_value(&config)).await;
    assert_eq!(
        s.manager.describe("pi").await.unwrap()["capabilities"]["steer"],
        true
    );
    send(&s, "one", json!({})).await;
    eventually("pi is answering", || async {
        transcript(&s).contains("working")
    })
    .await;
    steer(&s, "s", "one", "change direction").await;
    eventually("steer reached pi", || async {
        sent(&s, "prompt").len() == 2
    })
    .await;
    stop(&s, "s", "one").await;
    assert_eq!(sent(&s, "prompt")[1]["streamingBehavior"], "steer");
    let shown = transcript(&s);
    assert!(
        shown.contains("pi had not read — change direction — then review"),
        "{shown}"
    );
    assert_eq!(s.manager.list().await.agents[0].live_sessions, 0);
    let log = s.log();
    let methods: Vec<_> = log.iter().filter_map(|f| f["type"].as_str()).collect();
    assert!(
        methods
            .windows(2)
            .any(|pair| pair == ["clear_queue", "abort"]),
        "{methods:?}"
    );
}

/// A process or worker restart must not create a new conversation.
#[tokio::test]
async fn idle_and_worker_restart_both_resume_the_session_file() {
    let mut s = boot(script()).await;
    for turn in ["a", "b", "c"] {
        send(&s, turn, json!({})).await;
        assert_eq!(s.completed("s", turn).await["status"], "completed");
        let row = s.host.state_value(SESSION_SCOPE, "s").unwrap();
        assert_eq!(row["acp_session_id"], SESSION);
        if turn == "a" {
            idle(&s).await;
        }
        if turn == "b" {
            s.manager.shutdown().await;
            s.manager = Manager::new(s.host.clone(), options(&s.agent));
            s.manager
                .apply_config(RawConfig::from_value(&s.config))
                .await;
        }
    }
    let resumed = s
        .log()
        .into_iter()
        .filter(|r| r["args"][2] == "--session-id" && r["args"][3] == SESSION)
        .count();
    assert_eq!(resumed, 2);
    assert!(!transcript(&s).contains("no_resume"));
}

/// A compact command isn't model input and need not end with agent_settled.
#[tokio::test]
async fn compact_takes_instructions_and_reports_its_end() {
    let mut script = script();
    script["pi"]["compact"] = json!({"data":{"summary":"The plan stays."}});
    let s = boot(script).await;
    send(&s, "a", json!({"message": words("/compact keep the plan")})).await;
    assert_eq!(s.completed("s", "a").await["status"], "completed");
    assert_eq!(
        sent(&s, "compact")[0]["customInstructions"],
        "keep the plan"
    );
    assert!(sent(&s, "prompt").is_empty());
    assert!(transcript(&s).contains("compacted"));
    assert!(transcript(&s).contains("The plan stays."));
}

/// A refusal after streaming began must not end in a blank success.
#[tokio::test]
async fn a_limit_ends_the_turn_with_the_providers_sentence() {
    let mut script = script();
    let why = "Usage limit reached. Try again tomorrow.";
    let body = json!({"error": {"message": why}});
    let error = format!("429 {body}");
    script["pi"]["prompt"] = json!({"after": [
        {"type": "message_end", "message": {"role": "assistant", "stopReason": "error", "errorMessage": error}},
        {"type": "agent_settled"}]});
    let s = boot(script).await;
    send(&s, "a", json!({})).await;
    let report = s.completed("s", "a").await;
    assert_eq!(report["status"], "failed");
    assert_eq!(report["reason"], why);
    assert!(transcript(&s).contains(why));
}

/// Text with an attached picture must keep both the bytes and the MIME type.
#[tokio::test]
async fn a_picture_and_the_words_about_it_go_in_the_same_prompt() {
    let s = boot(script()).await;
    let mut message = words("look here");
    message["content"].as_array_mut().unwrap().push(json!({
        "type": "image", "mime": "image/png", "data": "iVBORw0KGgo="
    }));
    send(&s, "a", json!({"message": message})).await;
    assert_eq!(s.completed("s", "a").await["status"], "completed");
    let prompt = &sent(&s, "prompt")[0];
    assert!(prompt["message"].as_str().unwrap().contains("look here"));
    assert_eq!(
        prompt["images"],
        json!([{"type": "image", "mimeType": "image/png", "data": "iVBORw0KGgo="}])
    );
}

/// A command handled inside an extension can finish without model events.
#[tokio::test]
async fn a_handled_command_asks_for_idle_without_an_agent_turn() {
    let mut script = script();
    script["pi"]["prompt"] = json!({"data": {"disposition": "handled"},
        "before": [{"type": "extension_ui_request", "method": "notify", "message": "Review finished."}]});
    let s = boot(script).await;
    send(&s, "a", json!({"message": words("/review")})).await;
    assert_eq!(s.completed("s", "a").await["status"], "completed");
    assert!(transcript(&s).contains("Review finished."));
}

/// Commands provided by the adapter should still be local, including
/// the session file and costs the person could look up with /session.
#[tokio::test]
async fn the_adapters_commands_do_not_reach_the_model() {
    let mut script = script();
    script["pi"]["get_session_stats"] =
        json!({"data":{"sessionFile":"/run/chat.jsonl", "cost":1.25}});
    let s = boot(script).await;
    for (turn, command) in [
        ("a", "/session"),
        ("b", "/name release notes"),
        ("c", "/autocompact off"),
    ] {
        send(&s, turn, json!({"message":words(command)})).await;
        assert_eq!(s.completed("s", turn).await["status"], "completed");
    }
    assert!(transcript(&s).contains("/run/chat.jsonl"));
    assert!(transcript(&s).contains("1.25"));
    assert_eq!(sent(&s, "set_session_name")[0]["name"], "release notes");
    assert_eq!(sent(&s, "set_auto_compaction")[0]["enabled"], false);
    assert!(sent(&s, "prompt").is_empty());
}

/// A burst of small deltas may outrun the bridge for many queue lengths.
/// Every piece must reach the transcript in order and the turn must end.
#[tokio::test]
async fn a_burst_of_five_thousand_lines_arrives_in_order() {
    let mut script = script();
    let pieces: Vec<_> = (0..5_000).map(|n| format!("{n:04}|")).collect();
    let mut burst: Vec<_> = pieces.iter().map(|piece| text(piece)).collect();
    burst.push(json!({"type":"agent_settled"}));
    script["pi"]["prompt"] = json!({"after":burst});
    let s = boot(script).await;
    send(&s, "burst", json!({})).await;
    let report = s.completed("s", "burst").await;
    assert_eq!(report["status"], "completed", "{report}");
    let entries = s.host.transcript("s");
    let shown: String = entries
        .iter()
        .filter_map(|entry| entry["message"]["content"].as_array())
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .collect();
    assert_eq!(shown, pieces.concat());
    s.manager.shutdown().await;
}
