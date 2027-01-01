#![cfg(feature = "test-fixtures")]
//! The probe against the fake ACP agent: what it sends, what it caches, and
//! how each failure ends.

mod support;

use std::time::{Duration, Instant};

use acp_client::cache::{AgentCache, ProbeStatus};
use acp_client::codex::route::Route;
use acp_client::config::{AgentEntry, check_agent};
use acp_client::probe::{ProbeTimings, initialize_params, probe};
use serde_json::{Value, json};
#[cfg(target_os = "linux")]
use support::agent_running;
use support::fake_agent::Scripted;
use support::{eventually, raw_question};

fn timings() -> ProbeTimings {
    ProbeTimings {
        initialize: Duration::from_secs(3),
        session_new: Duration::from_secs(3),
        usage_wait: Duration::from_millis(300),
        close: Duration::from_secs(1),
        stop_grace: Duration::from_millis(500),
        auth_status: Duration::from_secs(1),
        list: Duration::from_secs(3),
        history: Duration::from_secs(3),
        history_write: Duration::from_secs(3),
    }
}

/// How long a probe that waits out `initialize` may take in all.
fn hang_bound() -> Duration {
    let t = timings();
    t.initialize + t.stop_grace + Duration::from_secs(1)
}

/// The process's PATH as the agent PATH, as the worker's default options give.
fn worker_path() -> Option<String> {
    std::env::var("PATH").ok()
}

fn entry(raw: Value) -> AgentEntry {
    check_agent("fake", &raw).expect("a valid entry")
}

async fn probe_script(script: Value) -> (AgentCache, Scripted) {
    let agent = Scripted::new(script);
    let entry = entry(agent.entry());
    let cache = probe(
        &entry,
        &entry.env,
        Route::default(),
        None,
        &[],
        worker_path().as_deref(),
        &timings(),
    )
    .await;
    (cache, agent)
}

fn methods(agent: &Scripted) -> Vec<String> {
    let log = agent.log();
    log.iter()
        .filter_map(|f| f["method"].as_str().map(str::to_string))
        .collect()
}

fn logged<'a>(log: &'a [Value], method: &str) -> Option<&'a Value> {
    log.iter().find(|f| f["method"] == method)
}

#[tokio::test]
async fn a_healthy_agent_probes_ready_with_options_and_window() {
    let usage = json!({"sessionUpdate": "usage_update", "used": 10, "size": 200000});
    let (cache, agent) = probe_script(json!({"after": {"session/new": [usage]}})).await;
    assert_eq!(
        cache.status,
        ProbeStatus::Ready,
        "detail: {:?}",
        cache.detail
    );
    assert_eq!(cache.detail, None);
    assert_eq!(
        cache.model().and_then(|m| m.current),
        Some("fake-smart".into())
    );
    assert_eq!(cache.effort().map(|e| e.values.len()), Some(3));
    assert_eq!(cache.context_size, Some(200000));
    assert_eq!(cache.protocol_version, Some(1));
    assert_eq!(
        cache.agent_info.as_ref().map(|i| i.name.as_str()),
        Some("fake-acp-agent")
    );
    assert!(cache.caps.close && cache.caps.resume && cache.caps.prompt_image);
    assert!(cache.probed_at_ms > 0);
    let fingerprint = entry(agent.entry()).fingerprint();
    assert_eq!(cache.fingerprint, fingerprint);
}

#[tokio::test]
async fn the_probe_sends_initialize_v1_without_fs_or_terminal() {
    let (_, agent) = probe_script(json!({})).await;
    let log = agent.log();
    assert_eq!(log[0]["method"], "initialize");
    assert_eq!(log[0]["params"], initialize_params());
    assert_eq!(log[0]["params"]["protocolVersion"], 1);
    assert_eq!(log[0]["params"]["clientCapabilities"]["terminal"], false);
    assert_eq!(
        log[0]["params"]["clientCapabilities"]["auth"],
        json!({"terminal": true})
    );
    assert_eq!(
        log[0]["params"]["clientCapabilities"]["elicitation"],
        json!({"form": {}})
    );
}

/// The worker's answer to the agent's request `id`, once it is logged.
async fn answer_to(agent: &Scripted, id: &str) -> Value {
    let find = || agent.log().into_iter().find(|f| f["id"] == id);
    eventually(&format!("the agent got an answer to {id}"), || async {
        find().is_some()
    })
    .await;
    find().unwrap()["result"].clone()
}

#[tokio::test]
async fn a_question_during_the_probe_is_cancelled() {
    let script = json!({"after": {"session/new": [raw_question("e1", Some("fake-1"))]}});
    let (cache, agent) = probe_script(script).await;
    assert_eq!(answer_to(&agent, "e1").await, json!({"action": "cancel"}));
    assert_eq!(cache.status, ProbeStatus::Ready, "{:?}", cache.detail);
}

#[tokio::test]
async fn a_question_after_the_window_or_during_close_is_cancelled() {
    let usage = json!({"sessionUpdate": "usage_update", "used": 10, "size": 200000});
    // The close never answers, so the agent is still there to read the
    // answer to e2 when the probe stops it.
    let script = json!({
        "after": {"session/new": [usage, raw_question("e1", Some("fake-1"))]},
        "before": {"session/close": [raw_question("e2", Some("fake-1"))]},
        "answers": {"session/close": {"hang": true}},
    });
    let (cache, agent) = probe_script(script).await;
    assert_eq!(answer_to(&agent, "e1").await, json!({"action": "cancel"}));
    assert_eq!(answer_to(&agent, "e2").await, json!({"action": "cancel"}));
    assert_eq!(cache.status, ProbeStatus::Ready, "{:?}", cache.detail);
}

#[tokio::test]
async fn a_question_before_the_session_is_cancelled() {
    let script = json!({"before": {"session/new": [raw_question("e0", None)]}});
    let (cache, agent) = probe_script(script).await;
    assert_eq!(answer_to(&agent, "e0").await, json!({"action": "cancel"}));
    assert_eq!(cache.status, ProbeStatus::Ready, "{:?}", cache.detail);
}

/// The default initialize answer, advertising `auth/status` and a terminal
/// sign-in method, with `auth/status` answered by `status`.
fn auth_status_script(status: Value) -> Value {
    json!({"answers": {
        "initialize": {"result": {
            "protocolVersion": 1,
            "agentCapabilities": {
                "sessionCapabilities": {"close": {}},
                "auth": {"status": {}},
            },
            "authMethods": [{"id": "login", "name": "Log in", "type": "terminal", "args": ["--cli", "login"]}],
        }},
        "auth/status": status,
    }})
}

#[tokio::test]
async fn a_signed_out_answer_to_auth_status_is_sign_in() {
    let signed_out = json!({"result": {"state": "unauthenticated"}});
    let (cache, agent) = probe_script(auth_status_script(signed_out)).await;
    assert_eq!(
        cache.status,
        ProbeStatus::SignIn,
        "detail: {:?}",
        cache.detail
    );
    assert_eq!(methods(&agent), ["initialize", "auth/status"]);
    let log = agent.log();
    assert_eq!(logged(&log, "auth/status").unwrap()["params"], json!({}));
    let detail = cache.detail.unwrap();
    let run = if cfg!(unix) {
        "Sign in from this harness's settings, or run `"
    } else {
        "Run `"
    };
    assert!(detail.starts_with(run), "detail: {detail}");
    assert!(
        detail.ends_with(" --cli login` in a terminal"),
        "detail: {detail}"
    );
}

#[tokio::test]
async fn an_auth_status_that_is_not_signed_out_keeps_the_probe_going() {
    for answer in [
        json!({"result": {"state": "authenticated"}}),
        json!({"result": {"state": "unknown"}}),
        json!({"result": {}}),
        json!({"error": {"code": -32000, "message": "x"}}),
        json!({"error": {"code": -32601, "message": "x"}}),
    ] {
        let (cache, agent) = probe_script(auth_status_script(answer.clone())).await;
        assert_eq!(
            cache.status,
            ProbeStatus::Ready,
            "{answer}: {:?}",
            cache.detail
        );
        let sent = methods(&agent);
        assert_eq!(
            &sent[..3],
            ["initialize", "auth/status", "session/new"],
            "{answer}"
        );
    }
}

#[tokio::test]
async fn an_auth_status_that_hangs_is_waited_for_at_most_its_timeout() {
    let agent = Scripted::new(auth_status_script(json!({"hang": true})));
    let t = ProbeTimings {
        auth_status: Duration::from_millis(200),
        ..timings()
    };
    let started = Instant::now();
    let entry = entry(agent.entry());
    let cache = probe(
        &entry,
        &entry.env,
        Route::default(),
        None,
        &[],
        worker_path().as_deref(),
        &t,
    )
    .await;
    let bound = t.auth_status + t.usage_wait + t.close + t.stop_grace + Duration::from_millis(700);
    assert!(bound < t.initialize);
    assert!(started.elapsed() < bound, "took {:?}", started.elapsed());
    assert_eq!(
        cache.status,
        ProbeStatus::Ready,
        "detail: {:?}",
        cache.detail
    );
    assert_eq!(
        &methods(&agent)[..3],
        ["initialize", "auth/status", "session/new"]
    );
}

#[tokio::test]
async fn no_auth_status_when_the_agent_does_not_advertise_it() {
    let (cache, agent) = probe_script(json!({})).await;
    assert_eq!(cache.status, ProbeStatus::Ready);
    assert!(!methods(&agent).contains(&"auth/status".to_string()));
}

#[tokio::test]
async fn the_probe_opens_a_session_in_an_empty_temp_folder_with_no_mcp_servers() {
    let (cache, agent) = probe_script(json!({})).await;
    assert_eq!(cache.status, ProbeStatus::Ready);
    let log = agent.log();
    let params = &logged(&log, "session/new").expect("session/new sent")["params"];
    assert_eq!(params["mcpServers"], json!([]));
    let cwd = std::path::Path::new(params["cwd"].as_str().unwrap());
    assert!(cwd.starts_with(std::env::temp_dir()), "cwd {cwd:?}");
    assert!(
        !cwd.starts_with(agent.dir.path()),
        "not the script's folder"
    );
    assert!(
        !cwd.exists(),
        "the temporary folder is removed after the probe"
    );
}

#[tokio::test]
async fn the_probe_closes_the_session_only_when_advertised() {
    let (_, agent) = probe_script(json!({})).await;
    let log = agent.log();
    let close = logged(&log, "session/close").expect("session/close sent");
    assert_eq!(close["params"], json!({"sessionId": "fake-1"}));

    let no_close = json!({"answers": {"initialize": {"result": {
        "protocolVersion": 1,
        "agentCapabilities": {"loadSession": true, "sessionCapabilities": {"resume": {}}},
    }}}});
    let (cache, agent) = probe_script(no_close).await;
    assert_eq!(cache.status, ProbeStatus::Ready);
    assert!(!cache.caps.close);
    assert_eq!(methods(&agent), ["initialize", "session/new"]);
}

#[tokio::test]
async fn the_probe_deletes_its_session_after_the_close_only_when_advertised() {
    let (cache, agent) = probe_script(json!({})).await;
    assert!(!cache.caps.delete);
    assert!(!methods(&agent).iter().any(|m| m == "session/delete"));

    for protocol in [1, 2] {
        let agent = Scripted::new(json!({"delete": true, "protocol": protocol}));
        let mut raw = agent.entry();
        raw["protocol"] = json!(protocol);
        let path = worker_path();
        let entry = entry(raw);
        let cache = probe(
            &entry,
            &entry.env,
            Route::default(),
            None,
            &[],
            path.as_deref(),
            &timings(),
        )
        .await;
        assert_eq!(cache.status, ProbeStatus::Ready, "v{protocol}");
        assert_eq!(cache.protocol_version, Some(protocol), "v{protocol}");
        assert!(cache.caps.delete, "v{protocol}");
        let sent = methods(&agent);
        let tail: Vec<&str> = sent
            .iter()
            .rev()
            .take(2)
            .rev()
            .map(String::as_str)
            .collect();
        assert_eq!(tail, ["session/close", "session/delete"], "v{protocol}");
        let log = agent.log();
        let delete = logged(&log, "session/delete").unwrap();
        assert_eq!(
            delete["params"],
            json!({"sessionId": "fake-1"}),
            "v{protocol}"
        );
    }
}

#[tokio::test]
async fn a_failed_or_hanging_delete_still_leaves_the_agent_ready() {
    let error = json!({"error": {"code": -32603, "message": "delete broke"}});
    for answer in [error, json!({"hang": true})] {
        let started = Instant::now();
        let script = json!({"delete": true, "answers": {"session/delete": answer}});
        let (cache, agent) = probe_script(script).await;
        let t = timings();
        let bound = t.usage_wait + 2 * t.close + t.stop_grace + Duration::from_secs(1);
        assert!(started.elapsed() < bound, "took {:?}", started.elapsed());
        assert!(logged(&agent.log(), "session/delete").is_some());
        assert_eq!(cache.status, ProbeStatus::Ready, "{answer}");
        assert_eq!(cache.detail, None);
    }
}

#[tokio::test]
async fn minus_32000_on_session_new_is_sign_in() {
    let auth = json!({"answers": {"session/new": {"error": {"code": -32000, "message": "Authentication required"}}}});
    let (cache, _agent) = probe_script(auth).await;
    assert_eq!(cache.status, ProbeStatus::SignIn);
    assert_eq!(
        cache.detail.as_deref(),
        Some("Sign in from this harness's settings (Run `fake login` in the terminal)")
    );
}

#[tokio::test]
async fn a_missing_command_is_install() {
    let missing = entry(json!({"command": "acp-client-test-no-such-agent"}));
    let cache = probe(
        &missing,
        &missing.env,
        Route::default(),
        None,
        &[],
        worker_path().as_deref(),
        &timings(),
    )
    .await;
    assert_eq!(cache.status, ProbeStatus::Install);
    assert_eq!(
        cache.detail.as_deref(),
        Some("`acp-client-test-no-such-agent` was not found on the worker's PATH")
    );
}

#[tokio::test]
async fn an_agent_that_exits_at_start_is_failed_with_its_stderr() {
    let (cache, _agent) = probe_script(json!({"exit_on_start": 3, "stderr": ["boom"]})).await;
    assert_eq!(cache.status, ProbeStatus::Failed);
    let detail = cache.detail.unwrap();
    assert!(detail.contains("boom"), "detail: {detail}");
    assert!(detail.contains("initialize"), "detail: {detail}");
}

#[tokio::test]
async fn an_initialize_that_never_answers_fails_after_the_timeout() {
    let agent = Scripted::new(json!({"answers": {"initialize": {"hang": true}}}));
    let started = Instant::now();
    let hanging = entry(agent.entry());
    let probing = tokio::spawn(async move {
        probe(
            &hanging,
            &hanging.env,
            Route::default(),
            None,
            &[],
            worker_path().as_deref(),
            &timings(),
        )
        .await
    });
    eventually("initialize reached the agent", || async {
        !agent.log().is_empty()
    })
    .await;
    #[cfg(target_os = "linux")]
    assert!(
        agent_running(&agent),
        "the agent runs while the probe waits"
    );
    let cache = probing.await.unwrap();
    assert!(
        started.elapsed() < hang_bound(),
        "took {:?}",
        started.elapsed()
    );
    assert_eq!(cache.status, ProbeStatus::Failed);
    let detail = cache.detail.unwrap();
    assert!(detail.contains("initialize"), "detail: {detail}");
    #[cfg(target_os = "linux")]
    assert!(!agent_running(&agent), "the agent was stopped");
}

#[tokio::test]
async fn a_command_that_only_prints_text_fails_with_the_reason() {
    let shell = entry(json!({"command": "/bin/sh", "args": ["-c", "echo not an agent; sleep 30"]}));
    let started = Instant::now();
    let cache = probe(
        &shell,
        &shell.env,
        Route::default(),
        None,
        &[],
        worker_path().as_deref(),
        &timings(),
    )
    .await;
    assert!(
        started.elapsed() < hang_bound(),
        "took {:?}",
        started.elapsed()
    );
    assert_eq!(cache.status, ProbeStatus::Failed);
    let detail = cache.detail.unwrap();
    assert!(detail.contains("initialize"), "detail: {detail}");
    assert!(detail.contains("not ACP"), "detail: {detail}");
    assert!(detail.chars().count() <= 200);
}

#[tokio::test]
async fn no_usage_update_waits_then_is_ready_without_a_window() {
    let started = Instant::now();
    let (cache, _agent) = probe_script(json!({})).await;
    assert!(started.elapsed() >= timings().usage_wait);
    assert_eq!(cache.status, ProbeStatus::Ready);
    assert_eq!(cache.context_size, None);
    assert!(cache.model().is_some());
}

#[tokio::test]
async fn a_failed_close_still_leaves_the_agent_ready() {
    let failing = json!({"answers": {"session/close": {"error": {"code": -32603, "message": "close broke"}}}});
    let (cache, agent) = probe_script(failing).await;
    assert!(logged(&agent.log(), "session/close").is_some());
    assert_eq!(
        cache.status,
        ProbeStatus::Ready,
        "detail: {:?}",
        cache.detail
    );
    assert_eq!(cache.detail, None);
    assert_eq!(
        cache.model().and_then(|m| m.current),
        Some("fake-smart".into())
    );
}

#[tokio::test]
async fn a_hanging_close_still_leaves_the_agent_ready() {
    let started = Instant::now();
    let (cache, agent) = probe_script(json!({"answers": {"session/close": {"hang": true}}})).await;
    let t = timings();
    let bound = t.usage_wait + t.close + t.stop_grace + Duration::from_secs(1);
    assert!(started.elapsed() < bound, "took {:?}", started.elapsed());
    assert!(logged(&agent.log(), "session/close").is_some());
    assert_eq!(
        cache.status,
        ProbeStatus::Ready,
        "detail: {:?}",
        cache.detail
    );
    assert_eq!(
        cache.model().and_then(|m| m.current),
        Some("fake-smart".into())
    );
}
