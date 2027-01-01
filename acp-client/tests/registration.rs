#![cfg(feature = "test-fixtures")]
//! The per-agent functions on the fake host: what each configuration
//! registers, how describe answers from the cache, and how the probe fills it.

mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use acp_client::cache::{AgentCache, AgentInfo, SCOPE};
use acp_client::config::{RawConfig, check_agent};
use acp_client::functions::ProbeRequest;
use acp_client::manager::{Manager, ManagerOptions};
use acp_client::permission::AnswerRequest;
use acp_client::probe::ProbeTimings;
use serde_json::{Value, json};
use support::fake_agent::Scripted;
use support::{FakeHost, RegOp, eventually};

const ADOPT: &str = "acp-fake::harness::adopt";
const ANSWER: &str = "acp-fake::harness::answer";
const CANCEL: &str = "acp-fake::harness::cancel";
const COMMANDS: &str = "acp-fake::harness::commands";
const DESCRIBE: &str = "acp-fake::harness::describe";
const MODELS: &str = "acp-fake::harness::models";
const OPTIONS_GET: &str = "acp-fake::harness::options::get";
const OPTIONS_ON_CHANGED: &str = "acp-fake::harness::options::on-changed";
const OPTIONS_RESET: &str = "acp-fake::harness::options::reset";
const OPTIONS_SET: &str = "acp-fake::harness::options::set";
const RELEASE: &str = "acp-fake::harness::release";
const SESSIONS: &str = "acp-fake::harness::sessions";
const TURN: &str = "acp-fake::harness::turn";
const TASK: &str = "acp-fake::task";

fn timings() -> ProbeTimings {
    ProbeTimings {
        initialize: Duration::from_secs(1),
        session_new: Duration::from_secs(1),
        usage_wait: Duration::from_millis(200),
        close: Duration::from_secs(1),
        stop_grace: Duration::from_millis(500),
        auth_status: Duration::from_secs(1),
        list: Duration::from_secs(1),
        history: Duration::from_secs(1),
        history_write: Duration::from_secs(1),
    }
}

fn start() -> (Arc<FakeHost>, Arc<Manager>) {
    let host = FakeHost::new();
    let options = ManagerOptions {
        probe: timings(),
        ..ManagerOptions::default()
    };
    let manager = Manager::new(host.clone(), options);
    (host, manager)
}

async fn apply(manager: &Arc<Manager>, agents: Value) {
    let raw = RawConfig::from_value(&json!({ "agents": agents }));
    manager.apply_config(raw).await;
}

async fn describe(host: &FakeHost) -> Value {
    host.invoke(DESCRIBE, json!({})).await.unwrap()
}

/// Waits until the boot probe stored its result; for agents with no stored cache.
async fn probed(manager: &Arc<Manager>) {
    eventually("the boot probe ended", || async {
        manager.cache("fake").await.is_some()
    })
    .await;
}

fn hang() -> Value {
    json!({"answers": {"initialize": {"hang": true}}})
}

fn initializes(agent: &Scripted) -> usize {
    agent
        .log()
        .iter()
        .filter(|f| f["method"] == "initialize")
        .count()
}

fn fingerprint(agent: &Scripted) -> String {
    check_agent("fake", &agent.entry()).unwrap().fingerprint()
}

fn stored_ready(fingerprint: &str) -> Value {
    let mut cache = AgentCache::new(fingerprint);
    cache.agent_info = Some(AgentInfo {
        name: "stored".into(),
        title: None,
        version: None,
    });
    serde_json::to_value(cache).unwrap()
}

#[tokio::test]
async fn each_enabled_agent_registers_describe_and_models_in_its_namespace() {
    let (host, manager) = start();
    let agent = Scripted::new(json!({}));
    let mut off = agent.entry();
    off["disabled"] = json!(true);
    apply(&manager, json!({"fake": agent.entry(), "off": off})).await;
    assert_eq!(
        host.registered_ids(),
        [
            ADOPT,
            ANSWER,
            CANCEL,
            COMMANDS,
            DESCRIBE,
            MODELS,
            OPTIONS_GET,
            OPTIONS_ON_CHANGED,
            OPTIONS_RESET,
            OPTIONS_SET,
            RELEASE,
            SESSIONS,
            TURN,
            TASK
        ]
    );
    for id in [
        ADOPT,
        ANSWER,
        CANCEL,
        COMMANDS,
        DESCRIBE,
        MODELS,
        OPTIONS_GET,
        OPTIONS_ON_CHANGED,
        OPTIONS_RESET,
        OPTIONS_SET,
        RELEASE,
        SESSIONS,
        TURN,
    ] {
        let def = host.def(id).unwrap();
        assert_eq!(def.metadata, json!({"internal": true}), "{id}");
    }
    assert!(
        host.def(SESSIONS).unwrap().request_format["properties"]
            .get("cwd")
            .is_some()
    );
    let changed = host.def(OPTIONS_ON_CHANGED).unwrap().request_format;
    assert_eq!(changed["required"], json!(["session_id"]));
    let description = host.def(DESCRIBE).unwrap().description;
    assert_eq!(description, "The ACP agent Fake as a Chat harness.");
    // Agents list and call `task`: it is not internal.
    let task = host.def(TASK).unwrap();
    assert_eq!(task.metadata, json!({}));
    assert!(
        task.description
            .starts_with("Delegate one task to Fake through ACP"),
        "{}",
        task.description
    );
    for needed in ["agent_tasks", "session_id", "BEFORE", "restarts"] {
        assert!(task.description.contains(needed), "{needed}");
    }
    let fields = &task.request_format["properties"];
    for field in ["task", "session_id", "parent_session_id", "cwd", "model"] {
        assert!(fields.get(field).is_some(), "{field}");
    }
    assert_eq!(task.request_format["required"], json!(["task"]));
}

#[tokio::test]
async fn an_invalid_entry_is_skipped_and_listed_as_an_issue() {
    let (host, manager) = start();
    let agent = Scripted::new(json!({}));
    apply(
        &manager,
        json!({"Bad": agent.entry(), "fake": agent.entry()}),
    )
    .await;
    assert_eq!(
        host.registered_ids(),
        [
            ADOPT,
            ANSWER,
            CANCEL,
            COMMANDS,
            DESCRIBE,
            MODELS,
            OPTIONS_GET,
            OPTIONS_ON_CHANGED,
            OPTIONS_RESET,
            OPTIONS_SET,
            RELEASE,
            SESSIONS,
            TURN,
            TASK
        ]
    );
    let list = manager.list().await;
    assert_eq!(list.issues[0].path, "agents.Bad");
    let keys: Vec<&str> = list.agents.iter().map(|r| r.agent.as_str()).collect();
    assert_eq!(keys, ["fake"]);
}

#[tokio::test]
async fn a_bad_protocol_names_the_field_and_skips_only_that_agent() {
    let (host, manager) = start();
    let agent = Scripted::new(json!({}));
    for value in [json!(0), json!(3), json!("2"), json!(1.5), json!(true)] {
        let mut bad = agent.entry();
        bad["protocol"] = value;
        apply(&manager, json!({"fake": agent.entry(), "bad": bad})).await;
        let list = manager.list().await;
        assert_eq!(list.issues.len(), 1);
        assert_eq!(list.issues[0].path, "agents.bad.protocol");
        assert_eq!(list.issues[0].message, "The ACP version must be 1 or 2.");
        assert_eq!(describe(&host).await["id"], "acp-fake");
        assert!(host.def("acp-bad::harness::turn").is_none());
    }
    // The form writes null for a field left empty.
    let mut unset = agent.entry();
    unset["protocol"] = Value::Null;
    apply(&manager, json!({"fake": unset})).await;
    assert!(manager.list().await.issues.is_empty());
    assert_eq!(manager.entry("fake").await.unwrap().protocol, 1);
}

#[tokio::test]
async fn a_changed_entry_unregisters_before_it_registers() {
    let (host, manager) = start();
    let agent = Scripted::new(json!({}));
    apply(&manager, json!({"fake": agent.entry()})).await;
    let mut renamed = agent.entry();
    renamed["name"] = json!("Fake Two");
    apply(&manager, json!({"fake": renamed})).await;
    // Only the describe, turn and task definitions name the agent.
    assert_eq!(
        host.ops()[14..],
        [
            RegOp::Unregister(DESCRIBE.into()),
            RegOp::Register(DESCRIBE.into()),
            RegOp::Unregister(TURN.into()),
            RegOp::Register(TURN.into()),
            RegOp::Unregister(TASK.into()),
            RegOp::Register(TASK.into()),
        ]
    );
    let description = host.def(DESCRIBE).unwrap().description;
    assert_eq!(description, "The ACP agent Fake Two as a Chat harness.");
    assert_eq!(describe(&host).await["name"], "Fake Two");
}

#[tokio::test]
async fn removing_or_disabling_an_entry_unregisters_its_functions() {
    let (host, manager) = start();
    let agent = Scripted::new(json!({}));
    apply(&manager, json!({"fake": agent.entry()})).await;
    let mut off = agent.entry();
    off["disabled"] = json!(true);
    apply(&manager, json!({"fake": off})).await;
    assert!(host.registered_ids().is_empty());
    assert!(host.ops().ends_with(&[
        RegOp::Unregister(ADOPT.into()),
        RegOp::Unregister(ANSWER.into()),
        RegOp::Unregister(CANCEL.into()),
        RegOp::Unregister(COMMANDS.into()),
        RegOp::Unregister(DESCRIBE.into()),
        RegOp::Unregister(MODELS.into()),
        RegOp::Unregister(OPTIONS_GET.into()),
        RegOp::Unregister(OPTIONS_ON_CHANGED.into()),
        RegOp::Unregister(OPTIONS_RESET.into()),
        RegOp::Unregister(OPTIONS_SET.into()),
        RegOp::Unregister(RELEASE.into()),
        RegOp::Unregister(SESSIONS.into()),
        RegOp::Unregister(TURN.into()),
        RegOp::Unregister(TASK.into())
    ]));

    apply(&manager, json!({"fake": agent.entry()})).await;
    assert_eq!(
        host.registered_ids(),
        [
            ADOPT,
            ANSWER,
            CANCEL,
            COMMANDS,
            DESCRIBE,
            MODELS,
            OPTIONS_GET,
            OPTIONS_ON_CHANGED,
            OPTIONS_RESET,
            OPTIONS_SET,
            RELEASE,
            SESSIONS,
            TURN,
            TASK
        ]
    );
    apply(&manager, json!({})).await;
    assert!(host.registered_ids().is_empty());
    assert!(manager.list().await.agents.is_empty());
}

#[tokio::test]
async fn describe_never_starts_a_process() {
    let (host, manager) = start();
    let agent = Scripted::new(hang());
    apply(&manager, json!({"fake": agent.entry()})).await;
    let started = Instant::now();
    let answer = describe(&host).await;
    assert!(started.elapsed() < Duration::from_millis(500));
    assert_eq!(answer["state"], "soon");
    eventually("the boot probe reached the agent", || async {
        initializes(&agent) == 1
    })
    .await;
    for _ in 0..5 {
        describe(&host).await;
        host.invoke(MODELS, json!({})).await.unwrap();
    }
    probed(&manager).await;
    assert_eq!(initializes(&agent), 1);
}

#[tokio::test]
async fn describe_answers_from_the_cache_while_a_probe_runs_then_shows_why_it_failed() {
    let (host, manager) = start();
    let shell = json!({"name": "Shell", "command": "/bin/sh", "args": ["-c", "echo not an agent; sleep 30"]});
    apply(&manager, json!({"fake": shell})).await;
    let started = Instant::now();
    let answer = describe(&host).await;
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(answer["state"], "soon");
    assert_eq!(answer["detail"], "Checking the agent");
    eventually("describe shows why the probe failed", || async {
        let answer = describe(&host).await;
        answer["state"] == "soon"
            && answer["detail"]
                .as_str()
                .is_some_and(|d| d.contains("initialize"))
    })
    .await;
}

#[tokio::test]
async fn the_probe_fills_describe_models_and_state() {
    let (host, manager) = start();
    let agent = Scripted::new(json!({}));
    apply(&manager, json!({"fake": agent.entry()})).await;
    eventually("describe is ready", || async {
        describe(&host).await["state"] == "ready"
    })
    .await;
    let models = host.invoke(MODELS, json!({})).await.unwrap();
    assert_eq!(models["models"].as_array().unwrap().len(), 2);
    let commands = host.invoke(COMMANDS, json!({})).await.unwrap();
    assert_eq!(commands, json!({"commands": []}));
    let stored = host
        .state_value(SCOPE, "fake")
        .expect("the cache is stored");
    assert_eq!(stored["fingerprint"], fingerprint(&agent));
    assert_eq!(stored["status"], "ready");
}

#[tokio::test]
async fn the_probe_fills_the_slash_commands() {
    let (host, manager) = start();
    let agent = Scripted::new(json!({"after": {"session/new": [
        {"sessionUpdate": "available_commands_update", "availableCommands": [
            {"name": "review", "description": "Review the changes", "input": {"hint": "focus"}},
        ]},
    ]}}));
    apply(&manager, json!({"fake": agent.entry()})).await;
    probed(&manager).await;
    assert_eq!(
        host.invoke(COMMANDS, json!({"_caller_worker_id": "w"}))
            .await
            .unwrap(),
        json!({"commands": [{"name": "review", "description": "Review the changes", "input_hint": "focus"}]})
    );
    let stored = host.state_value(SCOPE, "fake").unwrap();
    assert_eq!(stored["available_commands"][0]["name"], "review");
}

#[tokio::test]
async fn boot_answers_from_a_stored_cache_with_the_same_fingerprint() {
    let (host, manager) = start();
    let agent = Scripted::new(hang());
    host.set_state_value(SCOPE, "fake", stored_ready(&fingerprint(&agent)));
    apply(&manager, json!({"fake": agent.entry()})).await;
    assert_eq!(describe(&host).await["state"], "ready");
    eventually("the boot probe reached the agent", || async {
        initializes(&agent) == 1
    })
    .await;
    let answer = describe(&host).await;
    assert_eq!(answer["state"], "ready", "while the probe waits: {answer}");
    assert_eq!(answer["description"], "stored, over ACP");
}

#[tokio::test]
async fn a_cache_an_earlier_version_stored_lists_no_thinking_levels_as_a_mode() {
    let (host, manager) = start();
    let agent = Scripted::new(hang());
    // A model change left other effort values than the levels the modes hold.
    let values: Vec<Value> = (["off", "minimal", "low"].iter())
        .map(|id| json!({"value": id, "name": id}))
        .collect();
    let modes: Vec<Value> = (["off", "low", "xhigh", "max"].iter())
        .map(|id| json!({"id": id, "name": id}))
        .collect();
    let mut cache = AgentCache::new(&fingerprint(&agent));
    cache.protocol_version = Some(1);
    cache.absorb_session(&json!({"sessionId": "s", "configOptions": [{
        "id": "thought_level", "name": "Thinking", "category": "thought_level",
        "type": "select", "currentValue": "off", "options": values,
    }]}));
    // As that version kept them: the modes, and no word that they are thinking levels.
    cache.legacy_modes = Some(json!({"currentModeId": "off", "availableModes": modes}));
    let mut stored = serde_json::to_value(cache).unwrap();
    stored
        .as_object_mut()
        .unwrap()
        .remove("modes_were_thinking_levels");
    host.set_state_value(SCOPE, "fake", stored);
    apply(&manager, json!({"fake": agent.entry()})).await;
    // The probe hangs, so this is the stored cache.
    let cache = manager.cache("fake").await.unwrap();
    assert!(
        cache.chat_options().is_empty(),
        "{:?}",
        cache.chat_options()
    );
    assert!(cache.modes_were_thinking_levels);
}

#[tokio::test]
async fn a_probe_that_hears_no_commands_keeps_the_stored_ones() {
    let (host, manager) = start();
    let agent = Scripted::new(json!({}));
    let mut stored = stored_ready(&fingerprint(&agent));
    stored["available_commands"] = json!([{"name": "review", "description": "Review"}]);
    host.set_state_value(SCOPE, "fake", stored);
    apply(&manager, json!({"fake": agent.entry()})).await;
    eventually("the boot probe ended", || async {
        manager
            .cache("fake")
            .await
            .is_some_and(|c| c.probed_at_ms > 0)
    })
    .await;
    assert_eq!(
        host.invoke(COMMANDS, json!({})).await.unwrap(),
        json!({"commands": [{"name": "review", "description": "Review"}]})
    );
    let stored = host.state_value(SCOPE, "fake").unwrap();
    assert_eq!(stored["available_commands"][0]["name"], "review");
}

#[tokio::test]
async fn a_cache_for_another_fingerprint_is_ignored() {
    let (host, manager) = start();
    let agent = Scripted::new(hang());
    host.set_state_value(SCOPE, "fake", stored_ready("another"));
    apply(&manager, json!({"fake": agent.entry()})).await;
    let answer = describe(&host).await;
    assert_eq!(answer["state"], "soon");
    assert_eq!(answer["detail"], "Checking the agent");
}

#[tokio::test]
async fn agents_probe_waits_and_answers_the_row() {
    let (host, manager) = start();
    let agent = Scripted::new(json!({}));
    let mut off = agent.entry();
    off["disabled"] = json!(true);
    apply(&manager, json!({"fake": agent.entry(), "off": off})).await;
    eventually("describe is ready", || async {
        describe(&host).await["state"] == "ready"
    })
    .await;
    let auth = json!({"answers": {"session/new": {"error": {"code": -32000, "message": "Authentication required"}}}});
    agent.rewrite(auth);
    let row = manager.probe("fake").await.unwrap();
    assert_eq!(row.state, "sign_in");
    assert_eq!(
        row.detail.as_deref(),
        Some("Sign in from this harness's settings (Run `fake login` in the terminal)")
    );
    assert_eq!(describe(&host).await["state"], "sign_in");
    assert!(manager.probe("nobody").await.is_err());
    assert!(manager.probe("off").await.is_err());
}

#[tokio::test]
async fn requests_tolerate_underscore_keys() {
    let (host, manager) = start();
    let agent = Scripted::new(json!({}));
    apply(&manager, json!({"fake": agent.entry()})).await;
    let caller = json!({"_caller_worker_id": "w"});
    host.invoke(DESCRIBE, caller.clone()).await.unwrap();
    host.invoke(MODELS, caller).await.unwrap();
    let request: ProbeRequest =
        serde_json::from_value(json!({"agent": "fake", "_caller_worker_id": "w"})).unwrap();
    assert_eq!(request.agent, "fake");
    let answer: AnswerRequest = serde_json::from_value(json!({
        "session_id": "s1", "turn_id": "t1", "question_id": "q_t1_1", "_caller_worker_id": "w",
    }))
    .unwrap();
    assert_eq!(answer.question_id, "q_t1_1");
    assert!(answer.answers.is_empty() && !answer.dismissed);
}

#[tokio::test]
async fn list_rows_carry_state_detail_agent_name_and_version() {
    let (host, manager) = start();
    let agent = Scripted::new(json!({}));
    let mut off = agent.entry();
    off["disabled"] = json!(true);
    off["name"] = json!("Off");
    apply(&manager, json!({"fake": agent.entry(), "off": off})).await;
    eventually("describe is ready", || async {
        describe(&host).await["state"] == "ready"
    })
    .await;
    let list = manager.list().await;
    let rows = serde_json::to_value(&list.agents).unwrap();
    let command = agent.entry()["command"].clone();
    assert_eq!(
        rows,
        json!([
            {"agent": "fake", "harness": "acp-fake", "name": "Fake", "command": command, "state": "ready", "detail": null,
             "agent_name": "Fake Agent", "agent_version": "0.0.1", "live_sessions": 0, "builtin": false,
             "can_sign_in": false, "can_sign_out": false},
            {"agent": "off", "harness": "acp-off", "name": "Off", "command": command, "state": "disabled", "detail": null,
             "agent_name": null, "agent_version": null, "live_sessions": 0, "builtin": false,
             "can_sign_in": false, "can_sign_out": false},
        ])
    );
    assert!(list.issues.is_empty());
}
