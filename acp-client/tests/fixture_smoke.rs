#![cfg(feature = "test-fixtures")]
//! Proves the fake ACP agent through `process::spawn` and the JSON-RPC
//! client alone, with no worker around them.

mod support;

use std::collections::BTreeMap;
use std::future::Future;
use std::time::{Duration, Instant};

use acp_client::process::{AgentProcess, SpawnError, SpawnSpec, spawn};
use acp_client::rpc::{Inbound, RpcError};
use serde_json::{Value, json};
use support::fake_agent::{BIN, Scripted};
use support::{db_form, eventually};
use tokio::sync::mpsc::UnboundedReceiver;

async fn within<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), future)
        .await
        .expect("answered within 5 s")
}

fn start_with(
    agent: &Scripted,
    extra: &[(&str, &str)],
) -> (AgentProcess, UnboundedReceiver<Inbound>) {
    let mut env: BTreeMap<String, String> =
        serde_json::from_value(agent.entry()["env"].clone()).unwrap();
    env.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let path = std::env::var("PATH").ok();
    let spec = SpawnSpec {
        command: BIN,
        args: &[],
        env: &env,
        engine_url: None,
        iii_env: &[],
        session: None,
        path: path.as_deref(),
        cwd: agent.dir.path(),
    };
    spawn(&spec).unwrap()
}

fn start(agent: &Scripted) -> (AgentProcess, UnboundedReceiver<Inbound>) {
    start_with(agent, &[])
}

fn message(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

fn update(session: &str, update: Value) -> Inbound {
    Inbound::Notification {
        method: "session/update".into(),
        params: json!({"sessionId": session, "update": update}),
    }
}

async fn session_new(process: &AgentProcess) -> String {
    let answer = within(
        process
            .rpc
            .request("session/new", json!({"cwd": "/", "mcpServers": []})),
    )
    .await
    .unwrap();
    answer["sessionId"].as_str().unwrap().to_string()
}

async fn logged(agent: &Scripted, method: &str) {
    eventually(&format!("the log has {method}"), || async move {
        agent.log().iter().any(|frame| frame["method"] == method)
    })
    .await;
}

#[tokio::test]
async fn initialize_and_session_new_answer_the_defaults() {
    let agent = Scripted::new(json!({}));
    let (process, _inbound) = start(&agent);
    let init = within(
        process
            .rpc
            .request("initialize", json!({"protocolVersion": 1})),
    )
    .await
    .unwrap();
    assert_eq!(init["protocolVersion"], json!(1));
    assert_eq!(init["agentInfo"]["name"], json!("fake-acp-agent"));
    assert_eq!(init["agentCapabilities"]["loadSession"], json!(true));
    let new = within(
        process
            .rpc
            .request("session/new", json!({"cwd": "/", "mcpServers": []})),
    )
    .await
    .unwrap();
    assert_eq!(new["sessionId"], json!("fake-1"));
    let categories: Vec<&str> = new["configOptions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|option| option["category"].as_str().unwrap())
        .collect();
    assert_eq!(categories, ["model", "thought_level", "mode"]);
    assert_eq!(new["configOptions"][0]["currentValue"], json!("fake-smart"));
    assert_eq!(session_new(&process).await, "fake-2");
    let log = agent.log();
    assert_eq!(log[0]["method"], json!("initialize"));
    assert_eq!(log[0]["params"], json!({"protocolVersion": 1}));
}

#[tokio::test]
async fn a_prompt_streams_its_updates_then_answers_end_turn() {
    let agent = Scripted::new(json!({
        "prompts": [{"updates": [message("one"), message("two")]}],
    }));
    let (process, mut inbound) = start(&agent);
    let session = session_new(&process).await;
    let answer = within(process.rpc.request(
        "session/prompt",
        json!({"sessionId": session, "prompt": [{"type": "text", "text": "hi"}]}),
    ))
    .await
    .unwrap();
    assert_eq!(answer, json!({"stopReason": "end_turn"}));
    assert_eq!(inbound.try_recv(), Ok(update(&session, message("one"))));
    assert_eq!(inbound.try_recv(), Ok(update(&session, message("two"))));
}

#[tokio::test]
async fn a_permission_request_arrives_and_its_answer_is_logged() {
    let agent = Scripted::new(json!({
        "prompts": [{"permission": {
            "toolCall": {"toolCallId": "t1", "title": "Run ls"},
            "options": [
                {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
            ],
        }}],
    }));
    let (process, mut inbound) = start(&agent);
    let session = session_new(&process).await;
    let rpc = process.rpc.clone();
    let prompt = tokio::spawn(async move {
        rpc.request(
            "session/prompt",
            json!({"sessionId": session, "prompt": []}),
        )
        .await
    });
    let Some(Inbound::Request { id, method, params }) = within(inbound.recv()).await else {
        panic!("a request");
    };
    assert_eq!(id, json!("perm-1"));
    assert_eq!(method, "session/request_permission");
    assert_eq!(params["toolCall"]["title"], json!("Run ls"));
    assert_eq!(params["options"][1]["optionId"], json!("reject"));
    let outcome = json!({"outcome": {"outcome": "selected", "optionId": "allow"}});
    process.rpc.respond(id, Ok(outcome.clone())).unwrap();
    let answer = within(prompt).await.unwrap().unwrap();
    assert_eq!(answer, json!({"stopReason": "end_turn"}));
    let expected = json!({"jsonrpc": "2.0", "id": "perm-1", "result": outcome});
    eventually("the log has the permission answer", || async {
        agent.log().contains(&expected)
    })
    .await;
}

#[tokio::test]
async fn a_scripted_request_with_a_method_is_sent_with_it_and_waited_for() {
    let agent = Scripted::new(json!({
        "prompts": [{"permission": {"method": "elicitation/create", "params": db_form()}}],
    }));
    let (process, mut inbound) = start(&agent);
    let session = session_new(&process).await;
    let rpc = process.rpc.clone();
    let params = json!({"sessionId": session, "prompt": []});
    let prompt = tokio::spawn(async move { rpc.request("session/prompt", params).await });
    let Some(Inbound::Request { id, method, params }) = within(inbound.recv()).await else {
        panic!("a request");
    };
    assert_eq!(id, json!("perm-1"));
    assert_eq!(method, "elicitation/create");
    let mut expected = db_form();
    expected["sessionId"] = json!(session);
    assert_eq!(params, expected);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!prompt.is_finished(), "the prompt waits for the answer");
    process
        .rpc
        .respond(id, Ok(json!({"action": "cancel"})))
        .unwrap();
    let answer = within(prompt).await.unwrap().unwrap();
    assert_eq!(answer, json!({"stopReason": "end_turn"}));
}

#[tokio::test]
async fn an_update_with_jsonrpc_is_sent_as_it_is() {
    let withdraw =
        json!({"jsonrpc": "2.0", "method": "$/cancel_request", "params": {"requestId": "e1"}});
    let agent = Scripted::new(json!({
        "prompts": [{"updates": [withdraw, message("one")]}],
    }));
    let (process, mut inbound) = start(&agent);
    let session = session_new(&process).await;
    let answer = within(process.rpc.request(
        "session/prompt",
        json!({"sessionId": session, "prompt": []}),
    ))
    .await
    .unwrap();
    assert_eq!(answer, json!({"stopReason": "end_turn"}));
    let cancel_request = Inbound::Notification {
        method: "$/cancel_request".into(),
        params: json!({"requestId": "e1"}),
    };
    assert_eq!(inbound.try_recv(), Ok(cancel_request));
    assert_eq!(inbound.try_recv(), Ok(update(&session, message("one"))));
}

#[tokio::test]
async fn an_auth_error_keeps_code_minus_32000() {
    let agent = Scripted::new(json!({
        "answers": {"session/new": {"error": {"code": -32000, "message": "Authentication required"}}},
    }));
    let (process, _inbound) = start(&agent);
    let error = within(process.rpc.request("session/new", json!({})))
        .await
        .unwrap_err();
    assert!(
        matches!(error, RpcError::Remote { code: -32000, .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_list_of_answers_serves_one_per_request_and_repeats_the_last() {
    let agent = Scripted::new(json!({"answers": {"session/list": [
        {"result": {"sessions": [], "nextCursor": "c1"}},
        {"error": {"code": -32603, "message": "second"}},
        {"result": {"sessions": []}},
    ]}}));
    let (process, _inbound) = start(&agent);
    let ask = || within(process.rpc.request("session/list", json!({})));
    assert_eq!(ask().await.unwrap()["nextCursor"], "c1");
    let error = ask().await.unwrap_err();
    assert!(
        matches!(&error, RpcError::Remote { message, .. } if message == "second"),
        "{error:?}"
    );
    assert_eq!(ask().await.unwrap(), json!({"sessions": []}));
    assert_eq!(ask().await.unwrap(), json!({"sessions": []}));
}

#[tokio::test]
async fn ask_before_sends_a_request_and_answers_only_after_its_answer() {
    let agent = Scripted::new(json!({
        "answers": {"session/list": {"result": {"sessions": []}}},
        "ask_before": {"session/list": {"toolCall": {"toolCallId": "t1"}, "options": []}},
    }));
    let (process, mut inbound) = start(&agent);
    let rpc = process.rpc.clone();
    let list = tokio::spawn(async move { rpc.request("session/list", json!({})).await });
    let Some(Inbound::Request { id, method, .. }) = within(inbound.recv()).await else {
        panic!("a request");
    };
    assert_eq!(id, json!("perm-1"));
    assert_eq!(method, "session/request_permission");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !list.is_finished(),
        "the answer waits for the request's answer"
    );
    process
        .rpc
        .respond(id, Ok(json!({"outcome": {"outcome": "cancelled"}})))
        .unwrap();
    assert_eq!(
        within(list).await.unwrap().unwrap(),
        json!({"sessions": []})
    );
}

#[tokio::test]
async fn the_agent_records_the_folder_it_runs_in() {
    let agent = Scripted::new(json!({}));
    let (process, _inbound) = start(&agent);
    within(process.rpc.request("initialize", json!({})))
        .await
        .unwrap();
    assert_eq!(agent.cwds(), [agent.dir.path().canonicalize().unwrap()]);
}

#[tokio::test]
async fn a_stalled_prompt_answers_cancelled_after_session_cancel() {
    let agent = Scripted::new(json!({"prompts": [{"then": "stall"}]}));
    let (process, _inbound) = start(&agent);
    let session = session_new(&process).await;
    let rpc = process.rpc.clone();
    let params = json!({"sessionId": session, "prompt": []});
    let prompt = tokio::spawn(async move { rpc.request("session/prompt", params).await });
    logged(&agent, "session/prompt").await;
    process
        .rpc
        .notify("session/cancel", json!({"sessionId": session}))
        .unwrap();
    let answer = within(prompt).await.unwrap().unwrap();
    assert_eq!(answer, json!({"stopReason": "cancelled"}));
}

#[tokio::test]
async fn an_exit_mid_prompt_fails_the_prompt_with_closed() {
    let agent = Scripted::new(json!({
        "prompts": [{"updates": [message("partial")], "then": "exit", "exit_code": 1}],
    }));
    let (mut process, _inbound) = start(&agent);
    let session = session_new(&process).await;
    let answer = within(process.rpc.request(
        "session/prompt",
        json!({"sessionId": session, "prompt": []}),
    ))
    .await;
    assert_eq!(answer, Err(RpcError::Closed));
    assert_eq!(within(process.wait()).await.code, Some(1));
}

#[tokio::test]
async fn load_replays_before_it_answers() {
    let agent = Scripted::new(json!({
        "before": {"session/load": [message("old one"), message("old two")]},
    }));
    let (process, mut inbound) = start(&agent);
    let answer = within(process.rpc.request(
        "session/load",
        json!({"sessionId": "s-old", "cwd": "/", "mcpServers": []}),
    ))
    .await
    .unwrap();
    assert_eq!(answer, json!({}));
    assert_eq!(inbound.try_recv(), Ok(update("s-old", message("old one"))));
    assert_eq!(inbound.try_recv(), Ok(update("s-old", message("old two"))));
}

#[tokio::test]
async fn stop_kills_an_agent_that_ignores_stdin_eof() {
    let agent = Scripted::new(json!({"ignore_cancel": true, "prompts": [{"then": "stall"}]}));
    let (process, _inbound) = start(&agent);
    let session = session_new(&process).await;
    let rpc = process.rpc.clone();
    let params = json!({"sessionId": session, "prompt": []});
    let prompt = tokio::spawn(async move { rpc.request("session/prompt", params).await });
    logged(&agent, "session/prompt").await;
    let pid = process.pid().unwrap();
    let started = Instant::now();
    within(process.stop(Duration::from_millis(500))).await;
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(within(prompt).await.unwrap(), Err(RpcError::Closed));
    #[cfg(unix)]
    {
        // SAFETY: signal 0 sends nothing; it only asks whether the group has a member.
        let alive = unsafe { libc::kill(-(pid as libc::pid_t), 0) } == 0;
        assert!(!alive, "the agent's process group is still there");
    }
}

#[tokio::test]
async fn a_missing_command_is_not_found() {
    let env = BTreeMap::new();
    let cwd = std::env::temp_dir();
    let path = std::env::var("PATH").ok();
    let spec = SpawnSpec {
        command: "/nonexistent/acp-agent",
        args: &[],
        env: &env,
        engine_url: None,
        iii_env: &[],
        session: None,
        path: path.as_deref(),
        cwd: &cwd,
    };
    let Err(error) = spawn(&spec) else {
        panic!("spawned a missing command");
    };
    assert!(matches!(error, SpawnError::NotFound(_)), "{error:?}");
}

#[tokio::test]
async fn stderr_tail_redacts_env_values() {
    let agent = Scripted::new(json!({
        "stderr": ["starting", "token=abcdefgh123", "short=abc"],
        "exit_on_start": 0,
    }));
    let (mut process, _inbound) = start_with(&agent, &[("T", "abcdefgh123"), ("S", "abc")]);
    assert_eq!(within(process.wait()).await.code, Some(0));
    assert_eq!(
        process.stderr_tail(2),
        "token=[redacted]\nshort=abc",
        "a value under 8 characters is kept"
    );
    assert!(process.stderr_tail(10).starts_with("starting\n"));
}
