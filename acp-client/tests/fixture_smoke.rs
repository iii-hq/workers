#![cfg(feature = "test-fixtures")]
//! Proves the fake ACP agent through `process::spawn` and the JSON-RPC
//! client alone, with no worker around them.

mod support;

use std::collections::BTreeMap;
use std::future::Future;
use std::time::{Duration, Instant};

use acp_client::checked::Checked;
use acp_client::process::{AgentProcess, SpawnError, SpawnSpec, spawn};
use acp_client::rpc::{Inbound, RpcError};
use acp_client::wire::Wire;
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
        short: false,
        command: BIN,
        args: &[],
        env: &env,
        engine_url: None,
        iii_env: &[],
        session: None,
        path: path.as_deref(),
        cwd: agent.dir.path(),
        also: &[],
        checked: &Checked::unlooked(),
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
async fn a_scripted_request_with_an_id_is_sent_with_that_id_and_waited_for() {
    let agent = Scripted::new(json!({
        "prompts": [{"permission": {"id": 0, "method": "elicitation/create", "params": db_form()}}],
    }));
    let (process, mut inbound) = start(&agent);
    let session = session_new(&process).await;
    let rpc = process.rpc.clone();
    let params = json!({"sessionId": session, "prompt": []});
    let prompt = tokio::spawn(async move { rpc.request("session/prompt", params).await });
    let Some(Inbound::Request { id, .. }) = within(inbound.recv()).await else {
        panic!("a request");
    };
    assert_eq!(id, json!(0));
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
        short: false,
        command: "/nonexistent/acp-agent",
        args: &[],
        env: &env,
        engine_url: None,
        iii_env: &[],
        session: None,
        path: path.as_deref(),
        cwd: &cwd,
        also: &[],
        checked: &Checked::unlooked(),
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

/// An agent started and agreed to ACP v2, with a session open; what
/// `session/new` brought before its answer is read off.
async fn v2_session(agent: &Scripted) -> (AgentProcess, UnboundedReceiver<Inbound>, String) {
    let (process, mut inbound) = start(agent);
    let init = within(
        process
            .rpc
            .request("initialize", json!({"protocolVersion": 2})),
    )
    .await
    .unwrap();
    assert_eq!(init["protocolVersion"], 2);
    assert_eq!(process.rpc.wire(), Wire::V2);
    let session = session_new(&process).await;
    let commands = within(inbound.recv()).await.unwrap();
    assert!(
        matches!(&commands, Inbound::Notification { params, .. }
            if params["update"]["sessionUpdate"] == "available_commands_update"),
        "{commands:?}"
    );
    (process, inbound, session)
}

/// What the agent sent up to and with the next idle `state_update`.
async fn until_idle(inbound: &mut UnboundedReceiver<Inbound>) -> Vec<Inbound> {
    let mut seen = Vec::new();
    loop {
        let message = within(inbound.recv()).await.expect("the agent is up");
        let idle = matches!(&message, Inbound::State { state, .. } if state["state"] == "idle");
        seen.push(message);
        if idle {
            return seen;
        }
    }
}

/// `state` as the raw `state_update` it came in.
fn state(session: &str, mut state: Value) -> Inbound {
    state["sessionUpdate"] = json!("state_update");
    Inbound::State {
        session_id: session.into(),
        state,
    }
}

fn user_chunk(session: &str, message_id: &str, text: &str) -> Inbound {
    update(
        session,
        json!({"sessionUpdate": "user_message_chunk", "messageId": message_id, "content": {"type": "text", "text": text}}),
    )
}

fn prompt(session: &str, text: &str) -> Value {
    json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]})
}

#[tokio::test]
async fn protocol_2_answers_a_v2_offer_in_v2_shape_and_a_v1_offer_as_before() {
    let agent = Scripted::new(json!({"protocol": 2}));
    let (process, _inbound) = start(&agent);
    let init = within(
        process
            .rpc
            .request("initialize", json!({"protocolVersion": 2})),
    )
    .await
    .unwrap();
    assert_eq!(init["info"]["name"], "fake-acp-agent");
    assert_eq!(
        init["capabilities"]["session"]["prompt"]["image"],
        json!({})
    );
    assert_eq!(init["authMethods"][0]["methodId"], "login");
    let new = within(
        process
            .rpc
            .request("session/new", json!({"cwd": "/", "mcpServers": []})),
    )
    .await
    .unwrap();
    // Read through the normalizer, which names `configId` `id` again.
    assert_eq!(new["configOptions"][0]["id"], "model");
    assert_eq!(new["availableCommands"][0]["name"], "review");
    let resume = json!({"sessionId": "fake-1", "cwd": "/", "mcpServers": []});
    let resumed = within(process.rpc.request("session/resume", resume.clone()))
        .await
        .unwrap();
    assert_eq!(resumed["configOptions"][2]["id"], "mode");
    for method in ["session/load", "session/set_mode", "session/set_model"] {
        let error = within(process.rpc.request(method, resume.clone()))
            .await
            .unwrap_err();
        assert!(
            matches!(error, RpcError::Remote { code: -32601, .. }),
            "{method}: {error:?}"
        );
    }

    let (v1, _inbound) = start(&agent);
    let init = within(v1.rpc.request("initialize", json!({"protocolVersion": 1})))
        .await
        .unwrap();
    assert_eq!(init["protocolVersion"], 1);
    assert_eq!(init["agentCapabilities"]["loadSession"], true);
    assert_eq!(v1.rpc.wire(), Wire::V1);
}

#[tokio::test]
async fn auth_status_advertises_it_in_the_v2_initialize_answer() {
    for (script, status) in [
        (json!({"protocol": 2}), Value::Null),
        (json!({"protocol": 2, "auth_status": true}), json!({})),
    ] {
        let agent = Scripted::new(script);
        let (process, _inbound) = start(&agent);
        let offer = json!({"protocolVersion": 2});
        let init = within(process.rpc.request("initialize", offer))
            .await
            .unwrap();
        assert_eq!(init["capabilities"]["auth"]["status"], status);
    }
}

#[tokio::test]
async fn refuse_v2_answers_a_v2_offer_with_its_error_and_a_v1_offer_as_usual() {
    let error = json!({"code": -32602, "message": "Unsupported protocol version"});
    let agent = Scripted::new(json!({"protocol": 2, "refuse_v2": error}));
    let (process, _inbound) = start(&agent);
    let refused = within(
        process
            .rpc
            .request("initialize", json!({"protocolVersion": 2})),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(refused, RpcError::Remote { code: -32602, .. }),
        "{refused:?}"
    );
    assert!(process.rpc.refused_v2());
    let (v1, _inbound) = start(&agent);
    let init = within(v1.rpc.request("initialize", json!({"protocolVersion": 1})))
        .await
        .unwrap();
    assert_eq!(init["protocolVersion"], 1);
}

#[tokio::test]
async fn without_protocol_a_v2_offer_gets_the_v1_answer() {
    let agent = Scripted::new(json!({}));
    let (process, _inbound) = start(&agent);
    let answer = within(
        process
            .rpc
            .request("initialize", json!({"protocolVersion": 2})),
    )
    .await;
    assert!(answer.is_err(), "the client refuses a v1 answer to 2");
    assert!(process.rpc.refused_v2());
}

#[tokio::test]
async fn a_v2_prompt_echoes_answers_its_message_id_and_ends_on_idle() {
    let agent = Scripted::new(json!({
        "protocol": 2,
        "prompts": [{"updates": [message("one")], "stop_reason": "max_tokens"}],
    }));
    let (process, mut inbound, session) = v2_session(&agent).await;
    let answer = within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "hi")),
    )
    .await
    .unwrap();
    assert_eq!(answer, json!({"messageId": "msg-1"}));
    assert_eq!(
        until_idle(&mut inbound).await,
        [
            state(&session, json!({"state": "running", "background": []})),
            user_chunk(&session, "msg-1", "hi"),
            update(&session, message("one")),
            state(
                &session,
                json!({"state": "idle", "stopReason": "max_tokens", "background": []})
            ),
        ]
    );
}

#[tokio::test]
async fn a_v2_stall_ends_on_cancel_with_its_idle_keys_and_a_prompt_meanwhile_is_echoed_and_answered()
 {
    let meta = json!({"quota": {"token_count": null}});
    let agent = Scripted::new(
        json!({"protocol": 2, "prompts": [{"then": "stall", "idle_keys": {"_meta": meta}}]}),
    );
    let (process, mut inbound, session) = v2_session(&agent).await;
    let first = within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "hi")),
    )
    .await
    .unwrap();
    assert_eq!(first, json!({"messageId": "msg-1"}));
    let running = state(&session, json!({"state": "running", "background": []}));
    assert_eq!(within(inbound.recv()).await, Some(running));
    assert_eq!(
        within(inbound.recv()).await,
        Some(user_chunk(&session, "msg-1", "hi"))
    );
    let second = within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "more")),
    )
    .await
    .unwrap();
    assert_eq!(second, json!({"messageId": "msg-2"}));
    process
        .rpc
        .notify("session/cancel", json!({"sessionId": session}))
        .unwrap();
    assert_eq!(
        until_idle(&mut inbound).await,
        [
            user_chunk(&session, "msg-2", "more"),
            state(
                &session,
                json!({"state": "idle", "stopReason": "cancelled", "background": [], "_meta": meta})
            ),
        ]
    );
}

#[tokio::test]
async fn a_v2_step_error_answers_the_prompt_and_idle_error_ends_the_turn_with_it() {
    let failed = json!({"code": -32000, "message": "Authentication required"});
    let agent = Scripted::new(json!({
        "protocol": 2,
        "prompts": [{"error": {"code": -32603, "message": "not taken"}}, {"idle_error": failed}],
    }));
    let (process, mut inbound, session) = v2_session(&agent).await;
    let error = within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "hi")),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&error, RpcError::Remote { message, .. } if message == "not taken"),
        "{error:?}"
    );
    let answer = within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "again")),
    )
    .await
    .unwrap();
    assert_eq!(answer, json!({"messageId": "msg-1"}));
    let seen = until_idle(&mut inbound).await;
    assert_eq!(
        seen.last(),
        Some(&state(
            &session,
            json!({"state": "idle", "stopReason": "error", "error": failed, "background": []})
        ))
    );
    // The prompt not taken in sent nothing.
    assert_eq!(
        seen[..2],
        [
            state(&session, json!({"state": "running", "background": []})),
            user_chunk(&session, "msg-1", "again"),
        ]
    );
}

#[tokio::test]
async fn a_v2_step_with_steer_waits_for_a_prompt_and_answers_it_between_before_and_after() {
    let busy = json!({"sessionUpdate": "state_update", "state": "running"});
    let lost = json!({"code": -32603, "message": "not taken"});
    let agent = Scripted::new(json!({
        "protocol": 2,
        "prompts": [
            {"updates": [message("one")], "steer": {"before": [busy], "after": [message("two")]}},
            {"steer": {"error": lost}},
        ],
    }));
    let (process, mut inbound, session) = v2_session(&agent).await;
    let first = within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "hi")),
    )
    .await
    .unwrap();
    assert_eq!(first, json!({"messageId": "msg-1"}));
    let running = state(&session, json!({"state": "running", "background": []}));
    for expected in [
        running.clone(),
        user_chunk(&session, "msg-1", "hi"),
        update(&session, message("one")),
    ] {
        assert_eq!(within(inbound.recv()).await, Some(expected));
    }
    let second = within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "more")),
    )
    .await
    .unwrap();
    assert_eq!(second, json!({"messageId": "msg-2"}));
    assert_eq!(
        until_idle(&mut inbound).await,
        [
            state(&session, json!({"state": "running"})),
            user_chunk(&session, "msg-2", "more"),
            update(&session, message("two")),
            state(
                &session,
                json!({"state": "idle", "stopReason": "end_turn", "background": []})
            ),
        ]
    );

    // A steer the step answers with its error.
    within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "again")),
    )
    .await
    .unwrap();
    let error = within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "lost")),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&error, RpcError::Remote { message, .. } if message == "not taken"),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_v2_local_step_runs_after_its_answer_a_permission_waits_in_requires_action_and_a_resume_says_idle()
 {
    let ask = json!({"toolCall": {"toolCallId": "c1", "title": "ls"},
        "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}]});
    let agent = Scripted::new(json!({
        "protocol": 2,
        "prompts": [{"local": true, "permission": ask}],
    }));
    let (process, mut inbound, session) = v2_session(&agent).await;
    let answer = within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "/plan")),
    )
    .await
    .unwrap();
    assert_eq!(answer, json!({"messageId": "msg-1"}));
    for expected in [
        user_chunk(&session, "msg-1", "/plan"),
        state(&session, json!({"state": "running", "background": []})),
        state(
            &session,
            json!({"state": "requires_action", "background": []}),
        ),
    ] {
        assert_eq!(within(inbound.recv()).await, Some(expected));
    }
    let Some(Inbound::Request { id, method, .. }) = within(inbound.recv()).await else {
        panic!("the permission request");
    };
    assert_eq!(method, "session/request_permission");
    process.rpc.respond(id, Ok(json!({}))).unwrap();
    assert_eq!(
        until_idle(&mut inbound).await,
        [
            state(&session, json!({"state": "running", "background": []})),
            state(
                &session,
                json!({"state": "idle", "stopReason": "end_turn", "background": []})
            ),
        ]
    );
    // The effort option has Codex's id under the usual category.
    let new = within(
        process
            .rpc
            .request("session/new", json!({"cwd": "/", "mcpServers": []})),
    )
    .await
    .unwrap();
    assert_eq!(new["configOptions"][1]["id"], "reasoning_effort");
    assert_eq!(new["configOptions"][1]["category"], "thought_level");
    within(inbound.recv()).await;
    let resume = json!({"sessionId": session, "cwd": "/", "mcpServers": []});
    within(process.rpc.request("session/resume", resume))
        .await
        .unwrap();
    assert_eq!(
        within(inbound.recv()).await,
        Some(state(&session, json!({"state": "idle", "background": []})))
    );
}

#[tokio::test]
async fn a_v2_reject_answers_the_prompt_with_its_error_after_running_or_after_the_idle() {
    let error = json!({"code": -32603, "message": "not recorded"});
    let agent = Scripted::new(json!({
        "protocol": 2,
        "prompts": [
            {"reject": error, "updates": [message("tail")], "stop_reason": "cancelled"},
            {"reject": error, "reject_after_idle": true},
        ],
    }));
    let (process, mut inbound, session) = v2_session(&agent).await;
    let running = state(&session, json!({"state": "running", "background": []}));
    let rejected = within(
        process
            .rpc
            .request_fenced("session/prompt", prompt(&session, "hi")),
    )
    .await
    .unwrap_err();
    assert!(matches!(rejected, RpcError::Remote { code: -32603, .. }));
    assert_eq!(
        until_idle(&mut inbound).await,
        [
            running.clone(),
            Inbound::Fence(3),
            update(&session, message("tail")),
            state(
                &session,
                json!({"state": "idle", "stopReason": "cancelled", "background": []})
            ),
        ]
    );
    let rejected = within(
        process
            .rpc
            .request_fenced("session/prompt", prompt(&session, "again")),
    )
    .await;
    assert!(rejected.is_err());
    let mut seen = until_idle(&mut inbound).await;
    seen.push(within(inbound.recv()).await.unwrap());
    assert_eq!(
        seen,
        [
            running,
            state(
                &session,
                json!({"state": "idle", "stopReason": "end_turn", "background": []})
            ),
            Inbound::Fence(4),
        ]
    );
}

#[tokio::test]
async fn a_held_steer_error_goes_out_first_at_the_next_prompt_and_cancel_exit_exits() {
    let lost = json!({"code": -32800, "message": "cancelled"});
    let agent = Scripted::new(json!({
        "protocol": 2,
        "prompts": [
            {"steer": {"error": lost, "hold": true}},
            {},
            {"then": "stall", "cancel_exit": 3},
        ],
    }));
    let (mut process, mut inbound, session) = v2_session(&agent).await;
    within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "hi")),
    )
    .await
    .unwrap();
    let (steer_id, steered) = process
        .rpc
        .send_fenced("session/prompt", prompt(&session, "more"));
    // The step ends without answering the steer.
    let seen = until_idle(&mut inbound).await;
    assert!(!seen.contains(&Inbound::Fence(steer_id)), "{seen:?}");
    let (next_id, next) = process
        .rpc
        .send_fenced("session/prompt", prompt(&session, "next"));
    assert_eq!(within(inbound.recv()).await, Some(Inbound::Fence(steer_id)));
    let error = within(steered).await.unwrap_err();
    assert!(matches!(error, RpcError::Remote { code: -32800, .. }));
    let seen = until_idle(&mut inbound).await;
    assert!(seen.contains(&Inbound::Fence(next_id)), "{seen:?}");
    within(next).await.unwrap();

    within(
        process
            .rpc
            .request("session/prompt", prompt(&session, "stall")),
    )
    .await
    .unwrap();
    process
        .rpc
        .notify("session/cancel", json!({"sessionId": session}))
        .unwrap();
    assert_eq!(within(process.wait()).await.code, Some(3));
}
