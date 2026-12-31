#![cfg(feature = "test-fixtures")]
//! An agent's own sign-in against the fake ACP agent: its ways, its ends,
//! and what it lets out.

mod support;

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use acp_client::cache::ProbeStatus;
use acp_client::config::{Origin, RawConfig};
use acp_client::sign_in::{OVER, Phase, Secret, SignInState, SignInTimings};
#[cfg(unix)]
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
#[cfg(target_os = "linux")]
use support::agent_running;
use support::{
    Started, boot_with_options, eventually, fake_agent, fast_run, options, sh_quoted, wants_v2,
};

fn timings() -> SignInTimings {
    SignInTimings {
        whole: Duration::from_secs(30),
        kept: Duration::from_secs(30),
        status_wait: Duration::from_millis(500),
        // Longer than a test: only a test of its own has an open command probed.
        ready_every: Duration::from_secs(30),
    }
}

/// The fake agent, signed in or out through `account`, and speaking v2 when `v2`.
struct OnAccount {
    s: Started,
    account: PathBuf,
    _dir: tempfile::TempDir,
}

async fn signed_out(script: Value, v2: bool) -> OnAccount {
    signed_out_with(script, v2, timings()).await
}

async fn signed_out_with(script: Value, v2: bool, sign_in: SignInTimings) -> OnAccount {
    on_account(script, v2, sign_in, false).await
}

async fn signed_in(script: Value, v2: bool) -> OnAccount {
    on_account(script, v2, timings(), true).await
}

/// `account` is made before the boot when `signed_in`.
async fn on_account(
    mut script: Value,
    v2: bool,
    sign_in: SignInTimings,
    signed_in: bool,
) -> OnAccount {
    let dir = tempfile::tempdir().unwrap();
    let account = dir.path().join("account");
    if signed_in {
        std::fs::write(&account, "").unwrap();
    }
    script["account"] = json!(account);
    if v2 {
        script["protocol"] = json!(2);
    }
    let s = boot_on(script, v2, sign_in).await;
    let state = if signed_in { "ready" } else { "sign_in" };
    assert_eq!(row_state(&s).await, state);
    OnAccount {
        s,
        account,
        _dir: dir,
    }
}

async fn boot_on(script: Value, v2: bool, sign_in: SignInTimings) -> Started {
    let mut options = options(fast_run(), None);
    options.sign_in = sign_in;
    let entry = if v2 { wants_v2() } else { json!({}) };
    boot_with_options(script, entry, json!({}), options).await
}

async fn row_state(s: &Started) -> String {
    let list = s.manager.list().await;
    list.agents
        .iter()
        .find(|r| r.agent == "fake")
        .unwrap()
        .state
        .clone()
}

/// Asks `status` until `done` holds, for at most 10 s.
async fn until(
    s: &Started,
    first: SignInState,
    done: impl Fn(&SignInState) -> bool,
) -> SignInState {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut state = first;
    while !done(&state) {
        assert!(Instant::now() < deadline, "timed out at {state:?}");
        state = s
            .manager
            .sign_in_status(&state.id, state.version, None)
            .await
            .unwrap();
    }
    state
}

fn ended(state: &SignInState) -> bool {
    matches!(state.state, Phase::Done | Phase::Failed | Phase::Cancelled)
}

async fn run_to_end(s: &Started) -> SignInState {
    let started = s.manager.sign_in_start("fake", None).await.unwrap();
    until(s, started, ended).await
}

fn failure(state: &SignInState) -> String {
    assert_eq!(state.state, Phase::Failed, "{state:?}");
    let secret = state.secret.as_ref().expect("a failure says why");
    secret.message.clone().unwrap()
}

fn logged(s: &Started, method: &str) -> Vec<Value> {
    s.log()
        .into_iter()
        .filter(|f| f["method"] == method)
        .map(|f| f["params"].clone())
        .collect()
}

fn login(v2: bool) -> &'static str {
    if v2 { "auth/login" } else { "authenticate" }
}

const LINK: &str = "https://example.com/device";
const MESSAGE: &str = "Sign in and enter this code: ABCD-EFGH";

fn link_question(url: &str, message: &str) -> Value {
    json!({"method": "elicitation/create", "params": {"mode": "url", "elicitationId": "e1",
        "requestId": 2, "url": url, "message": message}})
}

/// The worker's answer to the agent's request `id`, if it got one.
fn answer_to(s: &Started, id: &str) -> Option<Value> {
    s.log()
        .into_iter()
        .find(|f| f["id"] == id && f.get("method").is_none())
}

#[tokio::test]
async fn one_method_starts_at_once_and_ends_signed_in() {
    for v2 in [false, true] {
        let OnAccount { s, account, _dir } = signed_out(json!({}), v2).await;
        let started = s.manager.sign_in_start("fake", None).await.unwrap();
        assert_eq!((started.agent.as_str(), started.version), ("fake", 1));
        assert_eq!(s.manager.sign_in_count("fake"), 0);
        let end = until(&s, started, ended).await;
        assert_eq!(end.state, Phase::Done, "v2 {v2}: {end:?}");
        assert_eq!(logged(&s, login(v2)), [json!({"methodId": "login"})]);
        assert!(account.exists());
        assert_eq!(row_state(&s).await, "ready");
        assert_eq!(s.manager.sign_in_count("fake"), 1);
    }
}

#[tokio::test]
async fn several_methods_wait_for_a_choice_and_a_link_only_one_comes_first() {
    let device = json!({"id": "device", "name": "Device code", "description": "Open a page"});
    let gate = tempfile::tempdir().unwrap();
    let held = gate.path().join("answer");
    let script = json!({"link_methods": [device], "wait_for": {"authenticate": held}});
    let OnAccount { s, _dir, .. } = signed_out(script, false).await;
    let started = s.manager.sign_in_start("fake", None).await.unwrap();
    let choose = until(&s, started, |st| st.state != Phase::Starting).await;
    assert_eq!(choose.state, Phase::Choose, "{choose:?}");
    let ids: Vec<&str> = choose.methods.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["device", "login"]);
    assert_eq!(choose.methods[0].name, "Device code");
    assert_eq!(choose.methods[0].description, "Open a page");

    let wrong = s.manager.sign_in_choose(&choose.id, "nope", None).await;
    assert_eq!(wrong.unwrap_err(), "The agent has no such sign-in method.");
    let still = s.manager.sign_in_status(&choose.id, 0, None).await.unwrap();
    assert_eq!(still, choose);

    let chosen = s
        .manager
        .sign_in_choose(&choose.id, "device", None)
        .await
        .unwrap();
    assert!(chosen.version > choose.version);
    assert_eq!(chosen.state, Phase::Waiting, "{chosen:?}");
    assert!(chosen.other_ways, "{chosen:?}");
    std::fs::write(&held, "").unwrap();
    let end = until(&s, chosen, ended).await;
    assert_eq!(end.state, Phase::Done, "{end:?}");
    assert_eq!(logged(&s, "authenticate"), [json!({"methodId": "device"})]);
}

#[tokio::test]
async fn a_link_shows_with_its_message_and_code_and_is_accepted() {
    for v2 in [false, true] {
        let script = json!({
            "ask_before": {login(v2): link_question(LINK, MESSAGE)},
            "answers": {login(v2): {"hang": true}},
        });
        let OnAccount { s, _dir, .. } = signed_out(script, v2).await;
        let started = s.manager.sign_in_start("fake", None).await.unwrap();
        let waiting = until(&s, started, |st| st.secret.is_some()).await;
        assert_eq!(waiting.state, Phase::Waiting, "v2 {v2}");
        assert_eq!(
            waiting.secret,
            Some(Secret {
                url: Some(LINK.into()),
                message: Some(MESSAGE.into()),
                code: Some("ABCD-EFGH".into()),
                ..Secret::default()
            })
        );
        assert!(!waiting.other_ways);
        eventually("the agent got the answer", || async {
            answer_to(&s, "perm-1").is_some()
        })
        .await;
        assert_eq!(
            answer_to(&s, "perm-1").unwrap()["result"],
            json!({"action": "accept"})
        );
        s.manager.sign_in_cancel(&waiting.id).await.unwrap();
    }
}

#[tokio::test]
async fn a_second_link_replaces_the_first() {
    let frame = |id: &str, url: &str, message: &str| {
        let mut frame = link_question(url, message);
        frame["jsonrpc"] = json!("2.0");
        frame["id"] = json!(id);
        frame
    };
    let second = "https://example.com/device?again";
    let script = json!({
        "before": {"authenticate": [frame("l1", LINK, MESSAGE), frame("l2", second, "Enter WXYZ-2345 instead")]},
        "answers": {"authenticate": {"hang": true}},
    });
    let OnAccount { s, _dir, .. } = signed_out(script, false).await;
    let started = s.manager.sign_in_start("fake", None).await.unwrap();
    let waiting = until(&s, started, |st| {
        st.secret.as_ref().and_then(|x| x.url.as_deref()) == Some(second)
    })
    .await;
    let secret = waiting.secret.unwrap();
    assert_eq!(secret.message.as_deref(), Some("Enter WXYZ-2345 instead"));
    assert_eq!(secret.code.as_deref(), Some("WXYZ-2345"));
    s.manager.sign_in_cancel(&waiting.id).await.unwrap();
}

#[tokio::test]
async fn a_long_message_keeps_its_code() {
    let message = format!(
        "{}Then enter WXYZ-2345 there.",
        "Open the page on any device you like. ".repeat(9)
    );
    let script = json!({
        "ask_before": {"authenticate": link_question(LINK, &message)},
        "answers": {"authenticate": {"hang": true}},
    });
    let OnAccount { s, _dir, .. } = signed_out(script, false).await;
    let started = s.manager.sign_in_start("fake", None).await.unwrap();
    let waiting = until(&s, started, |st| st.secret.is_some()).await;
    let secret = waiting.secret.unwrap();
    assert_eq!(secret.code.as_deref(), Some("WXYZ-2345"));
    assert_eq!(secret.message, Some(message));
    s.manager.sign_in_cancel(&waiting.id).await.unwrap();
}

#[tokio::test]
async fn a_link_that_is_not_http_fails_the_sign_in() {
    for url in ["javascript:alert(1)", "file:///etc/passwd"] {
        let script = json!({"ask_before": {"authenticate": link_question(url, MESSAGE)}});
        let OnAccount { s, account, _dir } = signed_out(script, false).await;
        let end = run_to_end(&s).await;
        assert_eq!(
            failure(&end),
            "The agent sent a link that is not a web address."
        );
        assert_eq!(end.secret.as_ref().unwrap().url, None);
        let answer = answer_to(&s, "perm-1");
        assert_ne!(
            answer.map(|a| a["result"].clone()),
            Some(json!({"action": "accept"}))
        );
        assert!(!account.exists());
    }
}

#[tokio::test]
async fn success_the_probe_contradicts_is_a_failure() {
    let script = json!({"answers": {"authenticate": {"result": {}}}});
    let OnAccount { s, _dir, .. } = signed_out(script, false).await;
    let end = run_to_end(&s).await;
    assert_eq!(failure(&end), "The agent still asks for a sign-in.");
    assert_eq!(row_state(&s).await, "sign_in");
}

#[tokio::test]
async fn an_agent_with_nothing_to_offer_says_so() {
    let methods = json!([{"id": "k", "name": "Key", "_meta": {"api-key": {}}}]);
    let OnAccount { s, _dir, .. } = signed_out(json!({"auth_methods": methods}), false).await;
    let detail = s.manager.cache("fake").await.unwrap().detail.unwrap();
    let end = run_to_end(&s).await;
    assert_eq!(
        failure(&end),
        format!("This agent has no sign-in that works from here. {detail}")
    );
    assert!(logged(&s, "authenticate").is_empty());
}

#[tokio::test]
async fn an_agent_that_dies_fails_the_sign_in_at_once() {
    let script =
        json!({"stderr": ["token store is locked"], "answers": {"authenticate": {"exit": 3}}});
    let OnAccount { s, _dir, .. } = signed_out(script, false).await;
    let at = Instant::now();
    let end = run_to_end(&s).await;
    assert!(at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
    let why = failure(&end);
    assert!(why.contains("token store is locked"), "{why}");
    // The login went out: the agent may have signed in before it died.
    assert_eq!(s.manager.sign_in_count("fake"), 1);
}

#[tokio::test]
async fn an_agent_that_dies_signed_in_ends_signed_in() {
    let gate = tempfile::tempdir().unwrap();
    let held = gate.path().join("answer");
    let script =
        json!({"wait_for": {"authenticate": held}, "answers": {"authenticate": {"exit": 3}}});
    let OnAccount { s, account, _dir } = signed_out(script, false).await;
    let first = waiting(&s).await;
    std::fs::write(&account, "").unwrap();
    std::fs::write(&held, "").unwrap();
    let end = until(&s, first, ended).await;
    assert_eq!(end.state, Phase::Done, "{end:?}");
    assert_eq!(s.manager.sign_in_count("fake"), 1);
}

#[tokio::test]
async fn an_agent_that_writes_what_is_not_acp_fails_at_once() {
    let script = json!({
        "before": {"authenticate": [format!("Open {LINK} and enter ABCD-EFGH")]},
        "answers": {"authenticate": {"hang": true}},
    });
    let OnAccount { s, _dir, .. } = signed_out(script, false).await;
    let at = Instant::now();
    let end = run_to_end(&s).await;
    assert!(at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
    assert_eq!(failure(&end), "The agent wrote output that is not ACP.");
}

#[tokio::test]
async fn the_agents_error_is_the_reason() {
    let error = json!({"error": {"code": -32000, "message": "denied"}});
    let OnAccount { s, _dir, .. } =
        signed_out(json!({"answers": {"authenticate": error}}), false).await;
    assert_eq!(failure(&run_to_end(&s).await), "denied");
    assert_eq!(s.manager.sign_in_count("fake"), 0);
}

#[tokio::test]
async fn methods_under_the_snake_case_key_are_found() {
    let script = json!({"auth_methods_key": "auth_methods"});
    let OnAccount { s, _dir, .. } = signed_out(script, false).await;
    let end = run_to_end(&s).await;
    assert_eq!(end.state, Phase::Done, "{end:?}");
}

fn hanging() -> Value {
    json!({"answers": {"authenticate": {"hang": true}}})
}

async fn waiting(s: &Started) -> SignInState {
    let started = s.manager.sign_in_start("fake", None).await.unwrap();
    until(s, started, |st| st.state == Phase::Waiting).await
}

#[tokio::test]
async fn cancel_ends_it_and_a_start_after_it_begins_anew() {
    let OnAccount { s, _dir, .. } = signed_out(hanging(), false).await;
    let first = waiting(&s).await;
    let cancelled = s.manager.sign_in_cancel(&first.id).await.unwrap();
    assert_eq!(cancelled.state, Phase::Cancelled);
    // Once the probe that follows an unanswered login is done too.
    #[cfg(target_os = "linux")]
    eventually("the agent stopped", || async { !agent_running(&s.agent) }).await;
    let again = s.manager.sign_in_cancel(&first.id).await.unwrap();
    assert_eq!(again, cancelled);
    let next = s.manager.sign_in_start("fake", None).await.unwrap();
    assert_ne!(next.id, first.id);
    s.manager.sign_in_cancel(&next.id).await.unwrap();
}

/// The fake agent deaf to SIGTERM, so only its input's end stops it.
#[cfg(unix)]
async fn boot_deaf(script: Value) -> Started {
    let run = format!("trap '' TERM; exec {}", sh_quoted(fake_agent::BIN));
    let entry = json!({"command": "/bin/sh", "args": ["-c", run]});
    let mut options = options(fast_run(), None);
    options.sign_in = timings();
    boot_with_options(script, entry, json!({}), options).await
}

#[cfg(unix)]
#[tokio::test]
async fn its_folder_is_removed_only_after_its_agent_stopped() {
    let mut script = hanging();
    script["eof_note"] = json!(true);
    let s = boot_deaf(script).await;
    let first = waiting(&s).await;
    s.manager.sign_in_cancel(&first.id).await.unwrap();
    // The first: the probe after the cancel starts another process.
    let eof = logged(&s, "eof");
    assert_eq!(eof.first(), Some(&json!({"cwd": true})));
    assert!(!s.agent.cwds()[1].exists());
}

#[cfg(unix)]
#[tokio::test]
async fn a_cancel_while_checking_waits_for_the_probe() {
    let dir = tempfile::tempdir().unwrap();
    // Outlives its input's end too: `checking` lasts the whole stop grace.
    let script = json!({"account": dir.path().join("account"), "ignore_cancel": true});
    let s = boot_deaf(script).await;
    let started = s.manager.sign_in_start("fake", None).await.unwrap();
    let checking = until(&s, started, |st| st.state == Phase::Checking).await;
    let end = s.manager.sign_in_cancel(&checking.id).await.unwrap();
    assert_eq!(end.state, Phase::Done, "{end:?}");
    assert_eq!(s.manager.sign_in_count("fake"), 1);
    assert_eq!(row_state(&s).await, "ready");
}

#[tokio::test]
async fn the_time_limit_does_not_end_a_check() {
    let gate = tempfile::tempdir().unwrap();
    let held = gate.path().join("answer");
    let short = SignInTimings {
        whole: Duration::from_secs(2),
        ..timings()
    };
    let script = json!({"wait_for": {"authenticate": held}});
    let OnAccount { s, account, _dir } = signed_out_with(script, false, short).await;
    let at = Instant::now();
    let first = waiting(&s).await;
    // The probe's `initialize` hangs until its own limit, past the sign-in's.
    s.agent
        .rewrite(json!({"account": account, "answers": {"initialize": {"hang": true}}}));
    std::fs::write(&held, "").unwrap();
    let end = until(&s, first, ended).await;
    assert!(at.elapsed() >= Duration::from_secs(2), "{:?}", at.elapsed());
    let why = failure(&end);
    assert!(!why.contains("took longer"), "{why}");
}

#[tokio::test]
async fn a_cancel_while_the_login_is_unanswered_still_counts_and_probes() {
    let OnAccount { s, account, _dir } = signed_out(hanging(), false).await;
    let first = waiting(&s).await;
    // The agent signed in but never said so.
    std::fs::write(&account, "").unwrap();
    let cancelled = s.manager.sign_in_cancel(&first.id).await.unwrap();
    assert_eq!(cancelled.state, Phase::Cancelled);
    assert_eq!(s.manager.sign_in_count("fake"), 1);
    eventually("the probe ran", || async { row_state(&s).await == "ready" }).await;
}

#[tokio::test]
async fn a_second_start_returns_the_running_one() {
    let OnAccount { s, _dir, .. } = signed_out(hanging(), false).await;
    let first = waiting(&s).await;
    let second = s.manager.sign_in_start("fake", None).await.unwrap();
    assert_eq!(second, first);
    s.manager.sign_in_cancel(&first.id).await.unwrap();
}

#[tokio::test]
async fn it_ends_when_its_time_is_up() {
    let short = SignInTimings {
        whole: Duration::from_secs(1),
        ..timings()
    };
    let OnAccount { s, _dir, .. } = signed_out_with(hanging(), false, short).await;
    let end = run_to_end(&s).await;
    assert_eq!(failure(&end), "The sign-in took longer than 1 second.");
    #[cfg(target_os = "linux")]
    eventually("the agent stopped", || async { !agent_running(&s.agent) }).await;
    assert_eq!(s.manager.sign_in_count("fake"), 1);
}

#[tokio::test]
async fn an_ended_one_is_gone_after_a_while() {
    let short = SignInTimings {
        kept: Duration::from_millis(200),
        ..timings()
    };
    let OnAccount { s, _dir, .. } = signed_out_with(json!({}), false, short).await;
    let end = run_to_end(&s).await;
    assert_eq!(
        s.manager.sign_in_status(&end.id, 0, None).await.unwrap(),
        end
    );
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        s.manager
            .sign_in_status(&end.id, 0, None)
            .await
            .unwrap_err(),
        OVER
    );
    assert_eq!(s.manager.sign_in_cancel(&end.id).await.unwrap_err(), OVER);
}

#[tokio::test]
async fn status_waits_for_something_new_and_then_answers_the_same() {
    let OnAccount { s, _dir, .. } = signed_out(hanging(), false).await;
    let first = waiting(&s).await;
    let at = Instant::now();
    let same = s
        .manager
        .sign_in_status(&first.id, first.version, None)
        .await
        .unwrap();
    assert!(
        at.elapsed() >= Duration::from_millis(450),
        "{:?}",
        at.elapsed()
    );
    assert_eq!(same, first);
    let at = Instant::now();
    let older = s.manager.sign_in_status(&first.id, 0, None).await.unwrap();
    assert!(at.elapsed() < Duration::from_millis(200));
    assert_eq!(older, first);
    s.manager.sign_in_cancel(&first.id).await.unwrap();
}

#[tokio::test]
async fn a_changed_or_removed_entry_ends_it() {
    let OnAccount { s, _dir, .. } = signed_out(hanging(), false).await;
    let first = waiting(&s).await;
    let mut changed = s.config.clone();
    changed["agents"]["fake"]["env"]["SOMETHING"] = json!("else");
    s.manager
        .apply_config(RawConfig::from_value(&changed))
        .await;
    let end = until(&s, first, ended).await;
    assert_eq!(failure(&end), "The agent's settings changed. Start again.");

    let second = waiting(&s).await;
    let mut removed = changed.clone();
    removed["agents"].as_object_mut().unwrap().remove("fake");
    s.manager
        .apply_config(RawConfig::from_value(&removed))
        .await;
    let end = until(&s, second, ended).await;
    assert_eq!(failure(&end), "The agent was removed or turned off.");
    #[cfg(target_os = "linux")]
    eventually("the agent stopped", || async { !agent_running(&s.agent) }).await;
}

#[tokio::test]
async fn shutdown_ends_it() {
    let OnAccount { s, _dir, .. } = signed_out(hanging(), false).await;
    let first = waiting(&s).await;
    s.manager.shutdown().await;
    let end = s.manager.sign_in_status(&first.id, 0, None).await.unwrap();
    // Not cancelled: nobody cancelled it.
    assert_eq!(failure(&end), "acp-client stopped.");
    #[cfg(target_os = "linux")]
    assert!(!agent_running(&s.agent));
    assert!(s.manager.sign_in_start("fake", None).await.is_err());
}

#[tokio::test]
async fn a_probe_after_shutdown_gives_no_row() {
    let OnAccount { s, _dir, .. } = signed_in(json!({}), false).await;
    s.manager.shutdown().await;
    assert_eq!(
        s.manager.probe("fake").await.unwrap_err(),
        "acp-client is stopping."
    );
}

#[tokio::test]
async fn a_partial_write_from_before_a_sign_in_is_dropped() {
    let OnAccount { s, _dir, .. } = signed_out(json!({}), false).await;
    let entry = s.manager.entry("fake").await.unwrap();
    let before = Origin::of(&entry, s.manager.sign_in_count("fake"));
    assert_eq!(run_to_end(&s).await.state, Phase::Done);
    s.manager
        .update_cache(&before, |c| c.status = ProbeStatus::SignIn)
        .await;
    assert_eq!(row_state(&s).await, "ready");
    let now = Origin::of(&entry, s.manager.sign_in_count("fake"));
    s.manager
        .update_cache(&now, |c| c.status = ProbeStatus::SignIn)
        .await;
    assert_eq!(row_state(&s).await, "sign_in");
}

#[tokio::test]
async fn only_the_sign_in_sees_the_display_and_says_it_shows_links() {
    const BROWSER: &str = "acp-client-sign-in-test-browser";
    // SAFETY: no other test of this binary reads `BROWSER`, and std's env
    // lock orders this against the `std::env::var` of the spawns.
    unsafe { std::env::set_var("BROWSER", BROWSER) };
    let s = boot_on(json!({}), false, timings()).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    s.completed("s1", "t1").await;
    run_to_end(&s).await;

    let envs = s.agent.envs();
    assert_eq!(envs.len(), 3, "the probe, the turn and the sign-in");
    let browsers: Vec<&Value> = envs.iter().map(|e| &e["BROWSER"]).collect();
    assert_eq!(browsers, [&Value::Null, &Value::Null, &json!(BROWSER)]);
    let links: Vec<bool> = s
        .agent
        .log()
        .iter()
        .filter(|f| f["method"] == "initialize")
        .map(|f| {
            f["params"]["clientCapabilities"]["elicitation"]
                .get("url")
                .is_some()
        })
        .collect();
    assert_eq!(links, [false, false, true]);
}

/// Every `tracing` line of this test binary, for the test that reads them.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The global subscriber, not a scoped one: a callsite another test's
/// thread reaches first would stay off for a scoped one.
fn capture() -> Lines {
    static LINES: std::sync::OnceLock<Lines> = std::sync::OnceLock::new();
    LINES
        .get_or_init(|| {
            let lines = Lines::default();
            let writer = lines.clone();
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish();
            tracing::subscriber::set_global_default(subscriber).unwrap();
            lines
        })
        .clone()
}

#[tokio::test]
async fn nothing_secret_is_logged() {
    let lines = capture();
    // Words no other test of this binary uses, since they all log here.
    let (link, message) = (
        "https://unlogged.example/device",
        "Unlogged words, code QWER-TYUI",
    );
    let methods = json!([{"id": "device-code-only-here", "name": "Device code"}]);
    let script = json!({"auth_methods": methods, "ask_before": {"authenticate": link_question(link, message)}});
    let OnAccount { s, _dir, .. } = signed_out(script, false).await;
    let end = run_to_end(&s).await;
    assert_eq!(end.state, Phase::Done, "{end:?}");

    // The command prints one, and the person types the other.
    #[cfg(unix)]
    {
        let command = r#"echo Unlogged output; read -r x; : > "$ACCOUNT""#;
        let OnAccount { s, _dir, .. } = boot_login(command, json!({}), false, timings()).await;
        let terminal = terminal(&s).await;
        printed(&s, &terminal.id, |t| t.contains("Unlogged output")).await;
        let typed = Some("unlogged-input\r".to_string());
        s.manager
            .sign_in_input(&terminal.id, typed, None, None)
            .await
            .unwrap();
        let end = until(&s, terminal, ended).await;
        assert_eq!(end.state, Phase::Done, "{end:?}");
    }

    let text = String::from_utf8(lines.0.lock().unwrap().clone()).unwrap();
    assert!(text.contains("device-code-only-here"), "{text}");
    for secret in [
        "unlogged.example",
        "QWER-TYUI",
        "Unlogged words",
        "Unlogged output",
        "unlogged-input",
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

/// The fake agent, and `login` as the command of its `terminal` method.
#[cfg(unix)]
async fn boot_login(login: &str, mut script: Value, v2: bool, sign_in: SignInTimings) -> OnAccount {
    let dir = tempfile::tempdir().unwrap();
    let account = dir.path().join("account");
    script["account"] = json!(account);
    let (id, env) = if v2 {
        ("methodId", json!([{"name": "GREETING", "value": "hello"}]))
    } else {
        ("id", json!({"GREETING": "hello"}))
    };
    let mut tty = json!({"name": "Terminal", "type": "terminal", "args": ["--login"], "env": env});
    tty[id] = json!("tty");
    script["auth_methods"] = json!([tty]);
    let mut entry = json!({});
    if v2 {
        script["protocol"] = json!(2);
        entry = wants_v2();
    }
    // Deaf to SIGTERM, so that it reads its input's end and logs it, as `boot_deaf` does.
    let run = format!(
        "case \" $* \" in *' --login '*) {login} ;; *) trap '' TERM; exec {} ;; esac",
        sh_quoted(fake_agent::BIN)
    );
    entry["command"] = json!("/bin/sh");
    entry["args"] = json!(["-c", run, "sh"]);
    entry["env"] = json!({"ACCOUNT": account});
    let mut options = options(fast_run(), None);
    options.sign_in = sign_in;
    let s = boot_with_options(script, entry, json!({}), options).await;
    assert_eq!(row_state(&s).await, "sign_in");
    OnAccount {
        s,
        account,
        _dir: dir,
    }
}

/// A new sign-in, past `starting`.
#[cfg(unix)]
async fn terminal(s: &Started) -> SignInState {
    let started = s.manager.sign_in_start("fake", None).await.unwrap();
    until(s, started, |st| st.state != Phase::Starting).await
}

/// Everything printed from position 0, read until `done` says so or 10 s passed.
#[cfg(unix)]
async fn printed(s: &Started, id: &str, done: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut bytes = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if done(&text) || Instant::now() > deadline {
            return text;
        }
        let offset = bytes.len() as u64;
        // No version is newer: only output, or the wait's end, answers.
        let state = s
            .manager
            .sign_in_status(id, u64::MAX, Some(offset))
            .await
            .unwrap();
        let over = ended(&state);
        match state.secret.and_then(|x| x.output.zip(x.output_start)) {
            Some((output, start)) => {
                assert_eq!(start, offset, "nothing was dropped");
                bytes.extend(STANDARD.decode(output).unwrap());
            }
            None if over => return text,
            None => {}
        }
    }
}

#[cfg(unix)]
async fn type_in(s: &Started, id: &str, text: &str) {
    let data = Some(text.to_string());
    s.manager.sign_in_input(id, data, None, None).await.unwrap();
}

#[cfg(unix)]
async fn resize(s: &Started, id: &str, cols: u16, rows: u16) {
    let size = Some((cols, rows));
    s.manager.sign_in_input(id, None, size, None).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_in_a_terminal_signs_in() {
    let command = r#"stty size; tail -n1 "$FAKE_ACP_LOG"; printf 'Name? '; read -r name; echo "hi $name $GREETING $TERM"; : > "$ACCOUNT""#;
    for v2 in [false, true] {
        let script = json!({"eof_note": true});
        let OnAccount { s, account, _dir } = boot_login(command, script, v2, timings()).await;
        let terminal = terminal(&s).await;
        assert_eq!(terminal.state, Phase::Terminal, "v2 {v2}: {terminal:?}");
        assert_eq!((terminal.cols, terminal.rows), (Some(80), Some(24)));
        let text = printed(&s, &terminal.id, |t| t.contains("Name? ")).await;
        assert!(text.contains("24 80"), "{text}");
        // The last line of the agent's log: its ACP process ended first.
        assert!(text.contains("\"eof\""), "{text}");
        type_in(&s, &terminal.id, "ada\r").await;
        let text = printed(&s, &terminal.id, |t| t.contains("hi ada")).await;
        assert!(text.contains("hi ada hello xterm-256color"), "{text}");
        let end = until(&s, terminal, ended).await;
        assert_eq!(end.state, Phase::Done, "v2 {v2}: {end:?}");
        assert_eq!((end.cols, end.rows), (Some(80), Some(24)));
        assert!(logged(&s, "authenticate").is_empty());
        assert!(logged(&s, "auth/login").is_empty());
        assert!(account.exists());
        assert_eq!(row_state(&s).await, "ready");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn unread_output_is_answered_at_once() {
    let command = "printf 'Name? '; read -r name";
    let OnAccount { s, _dir, .. } = boot_login(command, json!({}), false, timings()).await;
    let terminal = terminal(&s).await;
    let text = printed(&s, &terminal.id, |t| t.contains("Name? ")).await;
    let (id, version) = (&terminal.id, terminal.version);

    let at = Instant::now();
    let all = s.manager.sign_in_status(id, version, Some(0)).await;
    assert!(
        at.elapsed() < Duration::from_millis(200),
        "{:?}",
        at.elapsed()
    );
    let all = all.unwrap();
    assert_eq!(all.version, version);
    let secret = all.secret.unwrap();
    assert_eq!(secret.output_start, Some(0));
    assert_eq!(
        STANDARD.decode(secret.output.unwrap()).unwrap(),
        text.as_bytes()
    );

    for offset in [Some(text.len() as u64), None] {
        let at = Instant::now();
        let same = s.manager.sign_in_status(id, version, offset).await.unwrap();
        assert!(at.elapsed() >= Duration::from_millis(450), "{offset:?}");
        assert_eq!(same.secret, None, "{offset:?}");
        assert_eq!(same.version, version);
    }
    s.manager.sign_in_cancel(id).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_size_is_kept_and_the_same_size_repaints() {
    let command = "trap 'stty size' WINCH; echo up; while :; do sleep 0.01; done";
    let OnAccount { s, _dir, .. } = boot_login(command, json!({}), false, timings()).await;
    let terminal = terminal(&s).await;
    let id = &terminal.id;
    printed(&s, id, |t| t.contains("up")).await;
    let count = |t: &str| t.matches("30 100").count();

    resize(&s, id, 100, 30).await;
    let text = printed(&s, id, |t| count(t) == 1).await;
    assert_eq!(count(&text), 1, "{text}");
    let sized = s
        .manager
        .sign_in_status(id, terminal.version, None)
        .await
        .unwrap();
    assert_eq!((sized.cols, sized.rows), (Some(100), Some(30)));
    assert_eq!(sized.version, terminal.version + 1);
    assert_eq!(sized.other_ways, terminal.other_ways);

    // At least one more `30 100`, not always `29 100` too: the shell may join the two
    // signals, and dash runs its trap once more for a signal that came during the trap.
    resize(&s, id, 100, 30).await;
    let text = printed(&s, id, |t| count(t) >= 2).await;
    assert!(count(&text) >= 2, "{text}");
    let same = s.manager.sign_in_status(id, 0, None).await.unwrap();
    assert_eq!(
        (same.cols, same.rows, same.version),
        (Some(100), Some(30), sized.version)
    );

    resize(&s, id, 9999, 1).await;
    let clamped = s
        .manager
        .sign_in_status(id, sized.version, None)
        .await
        .unwrap();
    assert_eq!((clamped.cols, clamped.rows), (Some(500), Some(2)));
    s.manager.sign_in_cancel(id).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn the_same_size_again_and_again_does_not_hold_the_repaint() {
    let command = "trap 'stty size' WINCH; echo up; while :; do sleep 0.01; done";
    let OnAccount { s, _dir, .. } = boot_login(command, json!({}), false, timings()).await;
    let terminal = terminal(&s).await;
    let id = &terminal.id;
    printed(&s, id, |t| t.contains("up")).await;
    // Closer together than the repaint takes: the size must still come back.
    let again = async {
        loop {
            resize(&s, id, 80, 24).await;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let text = tokio::select! {
        () = again => unreachable!(),
        text = printed(&s, id, |t| t.contains("24 80")) => text,
    };
    assert!(text.contains("24 80"), "{text}");
    s.manager.sign_in_cancel(id).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn the_window_that_asks_owns_the_terminal_to_the_end() {
    let OnAccount { s, _dir, .. } =
        boot_login("echo up; sleep 30", json!({}), false, timings()).await;
    let terminal = terminal(&s).await;
    let (id, version) = (&terminal.id, terminal.version);
    assert_eq!(terminal.owner, None);
    let input = |data: Option<&str>, size, owner: Option<&str>| {
        let (data, owner) = (data.map(str::to_string), owner.map(str::to_string));
        s.manager.sign_in_input(id, data, size, owner)
    };
    let newer = |version| s.manager.sign_in_status(id, version, None);

    input(None, None, Some("a")).await.unwrap();
    let owned = newer(version).await.unwrap();
    assert_eq!(owned.owner.as_deref(), Some("a"));
    assert_eq!(owned.version, version + 1);
    assert_eq!((owned.cols, owned.rows), (Some(80), Some(24)));

    // A window that asks later keeps it, though the size asked before comes after.
    input(None, Some((100, 30)), Some("b")).await.unwrap();
    let given = s.manager.sign_in_start("fake", Some("c".into())).await;
    let given = given.unwrap();
    assert_eq!(
        (given.owner.as_deref(), given.cols, given.version),
        (Some("c"), Some(80), version + 3)
    );
    let sized = newer(given.version).await.unwrap();
    assert_eq!(sized.owner.as_deref(), Some("c"));
    assert_eq!((sized.cols, sized.rows), (Some(100), Some(30)));
    let version = sized.version;

    // The same owner again, and an input without one, change nothing.
    input(None, None, Some("c")).await.unwrap();
    input(Some("x"), None, None).await.unwrap();
    let same = newer(version).await.unwrap();
    assert_eq!((same.owner.as_deref(), same.version), (Some("c"), version));

    for wrong in ["", &"x".repeat(65)] {
        let refused = input(None, None, Some(wrong)).await.unwrap_err();
        assert_eq!(refused, "An owner is 1 to 64 bytes.");
    }
    input(None, None, Some(&"x".repeat(64))).await.unwrap();
    let end = s.manager.sign_in_cancel(id).await.unwrap();
    assert_eq!(end.state, Phase::Cancelled);
    assert_eq!(end.owner, Some("x".repeat(64)));
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_that_fails_says_so_and_keeps_its_output() {
    let command = r#": > "$ACCOUNT"; echo no luck; exit 3"#;
    let OnAccount { s, _dir, .. } = boot_login(command, json!({}), false, timings()).await;
    let end = run_to_end(&s).await;
    let answer = s
        .manager
        .sign_in_status(&end.id, end.version, Some(0))
        .await
        .unwrap();
    assert_eq!(failure(&answer), "The sign-in command ended with code 3.");
    let output = answer.secret.unwrap().output.unwrap();
    let output = String::from_utf8(STANDARD.decode(output).unwrap()).unwrap();
    assert!(output.contains("no luck"), "{output}");
    assert_eq!((answer.cols, answer.rows), (Some(80), Some(24)));
    // It signed in before it failed: the probe after it tells.
    assert_eq!(s.manager.sign_in_count("fake"), 1);
    eventually("the probe ran", || async { row_state(&s).await == "ready" }).await;
}

/// `timings` with a command that is still open probed every `ms`.
#[cfg(unix)]
fn probed_every(ms: u64) -> SignInTimings {
    SignInTimings {
        ready_every: Duration::from_millis(ms),
        ..timings()
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_that_stays_open_after_it_signed_in_ends_signed_in() {
    // As pi's terminal does after `/login`.
    let command = r#"printf 'Name? '; read -r name; : > "$ACCOUNT"; echo "in $name"; sleep 30"#;
    let OnAccount { s, account, _dir } =
        boot_login(command, json!({}), false, probed_every(100)).await;
    let terminal = terminal(&s).await;
    printed(&s, &terminal.id, |t| t.contains("Name? ")).await;
    type_in(&s, &terminal.id, "ada\r").await;
    let end = until(&s, terminal, ended).await;
    assert_eq!(end.state, Phase::Done, "{end:?}");
    assert!(account.exists());
    assert_eq!(row_state(&s).await, "ready");
    assert_eq!(s.manager.sign_in_count("fake"), 1);
    #[cfg(target_os = "linux")]
    eventually("the command stopped", || async { !agent_running(&s.agent) }).await;
}

#[cfg(unix)]
#[tokio::test]
async fn an_open_command_is_probed_once_per_change_of_its_screen() {
    let OnAccount { s, _dir, .. } =
        boot_login("echo up; sleep 30", json!({}), false, probed_every(100)).await;
    let before = logged(&s, "initialize").len();
    let terminal = terminal(&s).await;
    printed(&s, &terminal.id, |t| t.contains("up")).await;
    // The sign-in's own start of the agent, then the one probe of "up".
    let probes = || async { logged(&s, "initialize").len() == before + 2 };
    eventually("the open command was probed", probes).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(logged(&s, "initialize").len(), before + 2);
    let status = s.manager.sign_in_status(&terminal.id, 0, None).await;
    assert_eq!(status.unwrap().state, Phase::Terminal);
    s.manager.sign_in_cancel(&terminal.id).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_command_of_an_agent_that_was_ready_runs_until_it_exits() {
    let OnAccount { s, account, _dir } =
        boot_login("echo up; sleep 30", json!({}), false, probed_every(100)).await;
    std::fs::write(&account, "").unwrap();
    assert_eq!(s.manager.probe("fake").await.unwrap().state, "ready");
    let before = logged(&s, "initialize").len();
    let terminal = terminal(&s).await;
    printed(&s, &terminal.id, |t| t.contains("up")).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    // Only the sign-in's own start of the agent: no probe ended it.
    assert_eq!(logged(&s, "initialize").len(), before + 1);
    let status = s.manager.sign_in_status(&terminal.id, 0, None).await;
    assert_eq!(status.unwrap().state, Phase::Terminal);
    s.manager.sign_in_cancel(&terminal.id).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn exit_0_without_a_sign_in_is_a_failure() {
    let OnAccount { s, _dir, .. } = boot_login("exit 0", json!({}), false, timings()).await;
    let end = run_to_end(&s).await;
    assert_eq!(failure(&end), "The agent still asks for a sign-in.");
}

#[cfg(unix)]
#[tokio::test]
async fn a_cancel_stops_a_command_that_ignores_sigterm() {
    // It signed in before the cancel: the probe after it tells.
    let command = r#"trap '' TERM; : > "$ACCOUNT"; echo up; sleep 30"#;
    let OnAccount { s, _dir, .. } = boot_login(command, json!({}), false, timings()).await;
    let terminal = terminal(&s).await;
    printed(&s, &terminal.id, |t| t.contains("up")).await;
    let at = Instant::now();
    let cancelled = s.manager.sign_in_cancel(&terminal.id).await.unwrap();
    assert!(at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
    assert_eq!(cancelled.state, Phase::Cancelled);
    assert_eq!(s.manager.sign_in_count("fake"), 1);
    eventually("the probe ran", || async { row_state(&s).await == "ready" }).await;
    // Once the probe that follows it is done too.
    #[cfg(target_os = "linux")]
    eventually("the command stopped", || async { !agent_running(&s.agent) }).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_process_left_on_the_terminal_does_not_hold_the_end() {
    // It waits until that process has its own session: before that the shell's end takes it along.
    let command = r#"setsid sh -c ': > "$ACCOUNT.away"; exec sleep 5' & while [ ! -e "$ACCOUNT.away" ]; do sleep 0.01; done; : > "$ACCOUNT""#;
    let OnAccount { s, _dir, .. } = boot_login(command, json!({}), false, timings()).await;
    let at = Instant::now();
    let end = run_to_end(&s).await;
    assert_eq!(end.state, Phase::Done, "{end:?}");
    assert!(at.elapsed() < Duration::from_secs(4), "{:?}", at.elapsed());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn input_after_the_command_exited_is_refused() {
    // As above: a process of its own session holds the terminal, so the drain lasts.
    let command = r#"setsid sh -c ': > "$ACCOUNT.away"; exec sleep 5' & while [ ! -e "$ACCOUNT.away" ]; do sleep 0.01; done; echo bye"#;
    let OnAccount { s, _dir, .. } = boot_login(command, json!({}), false, timings()).await;
    let terminal = terminal(&s).await;
    let id = &terminal.id;
    printed(&s, id, |t| t.contains("bye")).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    let refused = loop {
        assert!(Instant::now() < deadline, "input was still taken");
        let typed = s
            .manager
            .sign_in_input(id, Some("x".into()), None, None)
            .await;
        if let Err(refused) = typed {
            break refused;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(refused, "This sign-in has no terminal open.");
    let state = s.manager.sign_in_status(id, 0, None).await.unwrap();
    assert_eq!(state.state, Phase::Terminal, "{state:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn the_time_limit_ends_a_terminal() {
    let short = SignInTimings {
        whole: Duration::from_secs(1),
        ..timings()
    };
    let OnAccount { s, _dir, .. } = boot_login("sleep 30", json!({}), false, short).await;
    let end = run_to_end(&s).await;
    assert_eq!(failure(&end), "The sign-in took longer than 1 second.");
    assert_eq!(s.manager.sign_in_count("fake"), 1);
    #[cfg(target_os = "linux")]
    eventually("the command stopped", || async { !agent_running(&s.agent) }).await;
}

#[cfg(unix)]
#[tokio::test]
async fn what_a_command_prints_as_it_is_stopped_is_kept() {
    let command = "trap 'echo stopped by TERM; exit 1' TERM; echo up; sleep 30 & wait";
    for cancel in [false, true] {
        let whole = if cancel { 30 } else { 1 };
        let sign_in = SignInTimings {
            whole: Duration::from_secs(whole),
            ..timings()
        };
        let OnAccount { s, _dir, .. } = boot_login(command, json!({}), false, sign_in).await;
        let terminal = terminal(&s).await;
        printed(&s, &terminal.id, |t| t.contains("up")).await;
        let end = if cancel {
            s.manager.sign_in_cancel(&terminal.id).await.unwrap()
        } else {
            until(&s, terminal, ended).await
        };
        let answer = s
            .manager
            .sign_in_status(&end.id, end.version, Some(0))
            .await
            .unwrap();
        let output = answer.secret.unwrap().output.unwrap();
        let output = String::from_utf8(STANDARD.decode(output).unwrap()).unwrap();
        assert!(
            output.contains("stopped by TERM"),
            "cancel {cancel}: {output}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn input_a_command_does_not_read_waits_up_to_a_bound() {
    // Raw and quiet: what is typed fills the kernel's buffer and stays there.
    let command = "stty raw -echo; echo up; sleep 30";
    let OnAccount { s, _dir, .. } = boot_login(command, json!({}), false, timings()).await;
    let terminal = terminal(&s).await;
    let id = &terminal.id;
    printed(&s, id, |t| t.contains("up")).await;
    let chunk = "x".repeat(64 * 1024);
    let mut taken = 0;
    let refused = loop {
        assert!(taken < 64, "4 MiB were taken");
        match s
            .manager
            .sign_in_input(id, Some(chunk.clone()), None, None)
            .await
        {
            Ok(_) => taken += 1,
            Err(refused) => break refused,
        }
        // The worker passes it on to the terminal, where the write blocks.
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    // 1 MiB always waits; the kernel holds some more.
    assert!(taken >= 16, "{taken}");
    assert_eq!(refused, "The command has not read what was typed before.");
    let at = Instant::now();
    let cancelled = s.manager.sign_in_cancel(id).await.unwrap();
    assert_eq!(cancelled.state, Phase::Cancelled);
    assert!(at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
}

/// Else two windows answer the command's first query, or none does.
#[cfg(unix)]
#[tokio::test]
async fn a_terminal_belongs_to_the_window_that_came_last() {
    let window = |name: &str| Some(name.to_string());
    let OnAccount { s, _dir, .. } = two_ways().await;
    let started = s.manager.sign_in_start("fake", window("a")).await.unwrap();
    assert_eq!(started.owner, window("a"));
    let choose = until(&s, started, |st| st.state == Phase::Choose).await;
    // The same window, opened again: the one that watches hears of it.
    let again = s.manager.sign_in_start("fake", window("b")).await.unwrap();
    assert_eq!(
        (&again.id, again.owner.clone(), again.version),
        (&choose.id, window("b"), choose.version + 1)
    );
    // A refused choice, no owner, the same one, or a wrong one changes nothing.
    let nope = s.manager.sign_in_choose(&choose.id, "nope", window("c"));
    assert!(nope.await.is_err());
    for same in [None, window("b")] {
        let same = s.manager.sign_in_start("fake", same).await.unwrap();
        assert_eq!((same.owner, same.version), (window("b"), again.version));
    }
    let wrong = [
        s.manager.sign_in_start("fake", window("")).await,
        s.manager
            .sign_in_choose(&choose.id, "tty", window(""))
            .await,
    ];
    for wrong in wrong {
        assert_eq!(wrong.unwrap_err(), "An owner is 1 to 64 bytes.");
    }
    // Two windows choose at once: the first choice counts, and the last one owns it.
    let (one, two) = tokio::join!(
        s.manager.sign_in_choose(&choose.id, "tty", window("c")),
        s.manager.sign_in_choose(&choose.id, "login", window("d")),
    );
    for chosen in [one.unwrap(), two.unwrap()] {
        assert_eq!((chosen.state, chosen.owner), (Phase::Terminal, window("d")));
    }
    let joined = s.manager.sign_in_start("fake", window("e")).await.unwrap();
    assert_eq!((joined.state, joined.owner), (Phase::Terminal, window("e")));
    s.manager.sign_in_cancel(&choose.id).await.unwrap();
}

/// The fake agent's `login` method beside the terminal, in the sign-in only.
#[cfg(unix)]
async fn two_ways() -> OnAccount {
    let script = json!({"link_methods": [{"id": "login", "name": "Log in"}]});
    boot_login("sleep 30", script, false, timings()).await
}

#[cfg(unix)]
#[tokio::test]
async fn a_terminal_is_one_of_several_ways() {
    let OnAccount { s, _dir, .. } = two_ways().await;
    let choose = terminal(&s).await;
    assert_eq!(choose.state, Phase::Choose, "{choose:?}");
    let chosen = s
        .manager
        .sign_in_choose(&choose.id, "tty", None)
        .await
        .unwrap();
    assert_eq!(chosen.state, Phase::Terminal, "{chosen:?}");
    assert!(chosen.other_ways, "{chosen:?}");
    s.manager.sign_in_cancel(&chosen.id).await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn input_needs_a_terminal_and_a_bound() {
    let OnAccount { s, _dir, .. } = two_ways().await;
    let choose = terminal(&s).await;
    let typed = |text: String| s.manager.sign_in_input(&choose.id, Some(text), None, None);
    assert_eq!(
        typed("x".into()).await.unwrap_err(),
        "This sign-in has no terminal open."
    );
    s.manager
        .sign_in_choose(&choose.id, "tty", None)
        .await
        .unwrap();
    assert_eq!(
        typed("x".repeat(64 * 1024 + 1)).await.unwrap_err(),
        "That is too much to send at once."
    );
    s.manager.sign_in_cancel(&choose.id).await.unwrap();
    assert_eq!(typed("x".into()).await.unwrap_err(), OVER);
}

fn logout(v2: bool) -> &'static str {
    if v2 { "auth/logout" } else { "logout" }
}

/// The fake agent's text, as its row names it.
const NAME: &str = "Fake";

#[tokio::test]
async fn signing_out_ends_signed_out() {
    for v2 in [false, true] {
        let OnAccount { s, account, _dir } = signed_in(json!({"logout": true}), v2).await;
        let row = s.manager.sign_out("fake").await.unwrap();
        assert_eq!(row.state, "sign_in", "v2 {v2}");
        assert!(row.can_sign_in && !row.can_sign_out, "{row:?}");
        assert_eq!(logged(&s, logout(v2)), [json!({})]);
        assert!(!account.exists());
        assert_eq!(s.manager.sign_in_count("fake"), 1);
    }
}

#[tokio::test]
async fn signing_out_is_refused_while_a_sign_in_runs() {
    let mut script = hanging();
    script["logout"] = json!(true);
    let OnAccount { s, account, _dir } = signed_in(script, false).await;
    let running = waiting(&s).await;
    assert_eq!(
        s.manager.sign_out("fake").await.unwrap_err(),
        format!("A sign-in to {NAME} is running. Cancel it first.")
    );
    assert!(logged(&s, "logout").is_empty());
    assert!(account.exists());
    s.manager.sign_in_cancel(&running.id).await.unwrap();
}

#[tokio::test]
async fn a_sign_in_is_refused_while_a_sign_out_runs() {
    let script = json!({"logout": true, "answers": {"logout": {"hang": true}}});
    let OnAccount { s, _dir, .. } = signed_in(script, false).await;
    let manager = s.manager.clone();
    let out = tokio::spawn(async move { manager.sign_out("fake").await });
    eventually("the logout went out", || async {
        !logged(&s, "logout").is_empty()
    })
    .await;
    assert_eq!(
        s.manager.sign_in_start("fake", None).await.unwrap_err(),
        format!("{NAME} is signing out. Try again in a moment.")
    );
    assert!(out.await.unwrap().is_err());
    assert!(s.manager.sign_in_start("fake", None).await.is_ok());
}

#[tokio::test]
async fn an_agent_that_cannot_sign_out_is_not_asked_to() {
    let OnAccount { s, account, _dir } = signed_in(json!({}), false).await;
    assert_eq!(
        s.manager.sign_out("fake").await.unwrap_err(),
        format!("{NAME} cannot sign out from here.")
    );
    assert!(logged(&s, "logout").is_empty());
    assert!(account.exists());
    assert_eq!(s.manager.sign_in_count("fake"), 0);
}

#[tokio::test]
async fn a_failed_sign_out_says_only_our_words() {
    let error = json!({"error": {"code": -32603, "message": "the keyring said no"}});
    for answer in [error, json!({"exit": 3}), json!({"hang": true})] {
        let refused = answer.get("error").is_some();
        let script = json!({"logout": true, "stderr": ["the keyring said no"],
            "answers": {"logout": answer.clone()}});
        let OnAccount { s, _dir, .. } = signed_in(script, false).await;
        assert_eq!(
            s.manager.sign_out("fake").await.unwrap_err(),
            format!("{NAME} did not sign out.")
        );
        assert_eq!(row_state(&s).await, "ready");
        // An exit or no answer leaves it unknown, so it counts.
        let count = if refused { 0 } else { 1 };
        assert_eq!(s.manager.sign_in_count("fake"), count, "{answer}");
    }
}

#[tokio::test]
async fn a_sign_out_with_no_answer_still_probes() {
    let script = json!({"logout": true, "answers": {"logout": {"hang": true}}});
    let OnAccount { s, account, _dir } = signed_in(script, false).await;
    let manager = s.manager.clone();
    let out = tokio::spawn(async move { manager.sign_out("fake").await });
    eventually("the logout went out", || async {
        !logged(&s, "logout").is_empty()
    })
    .await;
    // The agent signed out but never said so.
    std::fs::remove_file(&account).unwrap();
    assert_eq!(out.await.unwrap().unwrap().state, "sign_in");
    assert_eq!(row_state(&s).await, "sign_in");
}

#[tokio::test]
async fn a_sign_out_the_probe_contradicts_says_so() {
    let script = json!({"logout": true, "answers": {"logout": {"result": {}}}});
    let OnAccount { s, _dir, .. } = signed_in(script, false).await;
    assert_eq!(
        s.manager.sign_out("fake").await.unwrap_err(),
        format!(
            "{NAME} still answers after the sign-out. It may have another sign-in, such as an API key."
        )
    );
    assert_eq!(s.manager.sign_in_count("fake"), 1);
}

#[tokio::test]
async fn a_sign_out_that_waited_for_a_changed_entry_asks_nothing() {
    let script = json!({"logout": true, "answers": {"logout": {"hang": true}}});
    let OnAccount { s, _dir, .. } = signed_in(script, false).await;
    let first = {
        let manager = s.manager.clone();
        tokio::spawn(async move { manager.sign_out("fake").await })
    };
    eventually("the logout went out", || async {
        !logged(&s, "logout").is_empty()
    })
    .await;
    let second = {
        let manager = s.manager.clone();
        tokio::spawn(async move { manager.sign_out("fake").await })
    };
    // Lets the second take its snapshot and wait for the probe lock.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut changed = s.config.clone();
    changed["agents"]["fake"]["env"]["SOMETHING"] = json!("else");
    s.manager
        .apply_config(RawConfig::from_value(&changed))
        .await;
    assert!(first.await.unwrap().is_err());
    assert_eq!(
        second.await.unwrap().unwrap_err(),
        "The agent's settings changed. Start again."
    );
    assert_eq!(logged(&s, "logout").len(), 1);
}

/// A prompt that answers after `delay_ms`, with `error` when it has one.
fn slow_prompt(delay_ms: u64, error: Option<Value>) -> Value {
    let chunk = json!({"sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "ok"}});
    let mut step = json!({"delay_ms": delay_ms, "updates": [chunk]});
    if let Some(error) = error {
        step["error"] = error;
    }
    json!({"logout": true, "prompts": [step]})
}

async fn prompted(s: &Started) {
    eventually("the prompt went out", || async {
        !logged(s, "session/prompt").is_empty()
    })
    .await;
}

#[tokio::test]
async fn a_chat_gets_a_new_process_after_a_sign_in() {
    let OnAccount { s, _dir, .. } = signed_in(json!({"logout": true}), false).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    s.manager.sign_out("fake").await.unwrap();
    assert_eq!(run_to_end(&s).await.state, Phase::Done);

    let mark = s.log().len();
    s.turn("s1", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s1", "t2").await["status"], "completed");
    let after: Vec<Value> = s.log().split_off(mark);
    let methods: Vec<&str> = after.iter().filter_map(|f| f["method"].as_str()).collect();
    assert!(methods.contains(&"initialize"), "{methods:?}");
    let resumed = after.iter().find(|f| f["method"] == "session/resume");
    assert_eq!(resumed.expect("a resume")["params"]["sessionId"], "fake-1");
}

#[tokio::test]
async fn a_turn_that_runs_through_a_sign_out_ends_normally() {
    let OnAccount { s, account, _dir } = signed_in(slow_prompt(3000, None), false).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    prompted(&s).await;
    assert_eq!(s.manager.sign_out("fake").await.unwrap().state, "sign_in");
    assert!(
        s.host
            .reports("s1")
            .iter()
            .all(|r| r["kind"] != "completed"),
        "the turn must end after the sign-out"
    );
    assert!(!account.exists());
    assert_eq!(s.completed("s1", "t1").await["status"], "completed");
    assert_eq!(row_state(&s).await, "sign_in");
}

#[tokio::test]
async fn a_late_signed_out_from_an_older_process_changes_nothing() {
    let error = json!({"code": -32000, "message": "Authentication required"});
    let OnAccount { s, _dir, .. } = signed_in(slow_prompt(3000, Some(error)), false).await;
    s.turn("s1", "t1", json!({})).await.unwrap();
    prompted(&s).await;
    assert_eq!(run_to_end(&s).await.state, Phase::Done);
    assert!(
        s.host
            .reports("s1")
            .iter()
            .all(|r| r["kind"] != "completed"),
        "the turn must end after the sign-in"
    );
    assert_eq!(s.completed("s1", "t1").await["status"], "failed");
    assert_eq!(row_state(&s).await, "ready");
}
