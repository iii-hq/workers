//! Exercise the production host bridges, with no connected engine: denials
//! must happen before a guest's request can cross the worker boundary.
//! A guest's `harness::send` also reads the target session's harness, which
//! `guest_send_check` takes as a reader the tests answer.
use code_runner::agent_dispatch::{guest_send_check, validate_observer_call};
use code_runner::{node_bus::IIIEngine, python_bus::IIIBridge};
use iii_node_core::engine::Engine;
use iii_python_core::runner::GuestBridge;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const FORBIDDEN: &[&str] = &[
    "provider::openai-codex::login::start",
    "provider::openai-codex::login::poll",
    "provider::openai-codex::login::cancel",
    "provider::openai-codex::auth::status",
    "provider::openai-codex::auth::logout",
    "provider::openai-codex::auth::token",
    "provider::openai-codex::auth::future-operation",
    "provider-openai-codex::state::get",
    "provider-openai-codex::state::list",
    "provider-openai-codex::state::compare-and-set",
    "provider-openai-codex::state::future-operation",
    "harness::state::get",
    "harness::state::compare-and-set",
    "laptop::harness::state::compare-and-set",
    "harness::schedules::fire",
    "harness::function::call",
    "harness::function::resolve",
    "cron::state::get",
    "cron::state::list",
    "cron::state::compare-and-set",
    "laptop::cron::state::compare-and-set",
    "state::claim-namespace",
    "engine::observers::dispose",
    "mcp-client::servers::approve",
    "mcp-client::login::start",
    "acp-client::agents::probe",
    "acp-client::sessions::preview",
    "claude-code::sessions::list",
    "claude-code::on-session-deleted",
    "acp-x::harness::turn",
    "acp-x::harness::cancel",
    "acp-x::harness::answer",
    "acp-x::harness::steer",
    "claude-code::harness::steer",
    "claude-code::background::list",
    "claude-code::background::read",
    "claude-code::background::stop",
    "claude-code::background::on-changed",
    "acp-x::background::stop",
    "acp-x::harness::options::get",
    "acp-x::harness::options::set",
    "acp-x::harness::options::reset",
    "acp-x::harness::options::on-changed",
    "acp-x::harness::release",
    "acp-x::harness::adopt",
    "acp-x::harness::sessions",
    "ade::conversations::import",
    "ade::conversations::attach",
    "harness::schedules::fire",
    "harness::schedules::release",
    "harness::switch",
    "session::set-harness",
    "harness::handoff::render",
    "harness::handoff::later",
    "harness::turn::report",
    "harness::ask::open",
    "harness::ask::answer",
    "kanban::question::answer",
    "secrets::resolve",
    "secrets::set",
    "secrets::compare-and-set",
    "secrets::access",
    "secrets::delete",
    "secrets::import",
    "secrets::on-config-change",
    "secrets::on-changed",
    "secrets::future-operation",
];

async fn denied<T: std::fmt::Debug>(
    target: &str,
    call: impl std::future::Future<Output = Result<T, String>>,
) {
    let error = tokio::time::timeout(Duration::from_millis(100), call)
        .await
        .expect("operator-only calls must not wait on the engine")
        .expect_err("operator-only calls must be denied");
    assert!(
        error.contains("operator-only") && error.contains(target),
        "{error}"
    );
}

#[tokio::test]
async fn node_and_python_reject_operator_calls_including_queued_and_void_calls() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    for &target in FORBIDDEN {
        for action in [
            None,
            Some(r#"{"type":"void"}"#.into()),
            Some(r#"{"type":"enqueue","queue":"q"}"#.into()),
        ] {
            denied(target, node.call(target.into(), json!({}), 10_000, action)).await;
        }
        denied(target, python.call(target.into(), json!({}), 10_000)).await;
    }
}

/// A guest observer can neither observe an operator-only function (its
/// inputs and outputs would reach the guest's target) nor target one (it
/// would run on every call of the guest's source).
#[tokio::test]
async fn guest_observers_cannot_observe_or_target_operator_functions() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii);
    for &operator in FORBIDDEN {
        denied(
            operator,
            node.observe(json!({
                "source": { "function_id": operator },
                "target": "app::react",
                "options": { "id": "app::watch" },
            })),
        )
        .await;
        denied(
            operator,
            node.observe(json!({
                "source": { "function_id": "state::on-changed" },
                "target": operator,
                "options": { "id": "app::watch" },
            })),
        )
        .await;
    }
}

#[tokio::test]
async fn ordinary_calls_still_reach_the_transport() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    for target in [
        "state::get",
        "state::set",
        "provider::openai-codex::stream",
        "provider::openai-codex::authenticate",
        "provider-openai-codex::state-info",
        "secrets::list",
        "secrets::get",
        "secrets::status",
        "secrets::detect",
    ] {
        for call in [
            node.call(target.into(), Value::Null, 1, None),
            python.call(target.into(), Value::Null, 1),
        ] {
            let error = tokio::time::timeout(Duration::from_secs(1), call)
                .await
                .expect("disconnected transport returns promptly")
                .expect_err("engine is disconnected");
            assert!(!error.contains("operator-only"), "{target}: {error}");
        }
    }
}

/// A `session::get` reader that answers `response`, and its read count.
fn reader(
    response: Result<Value, String>,
) -> (
    Arc<AtomicUsize>,
    impl FnOnce(String) -> std::future::Ready<Result<Value, String>>,
) {
    let reads = Arc::new(AtomicUsize::new(0));
    let counted = reads.clone();
    let read = move |_session_id: String| {
        counted.fetch_add(1, Ordering::SeqCst);
        std::future::ready(response)
    };
    (reads, read)
}

fn stored_in(harness: &str) -> Result<Value, String> {
    Ok(json!({ "meta": { "session_id": "s-1", "harness": harness } }))
}

#[tokio::test]
async fn a_guest_send_naming_another_harness_is_refused() {
    let send = json!({ "harness": "acp-x", "session_id": "s-1", "message": "hi" });
    let (reads, read) = reader(stored_in("iii"));
    let error = guest_send_check(&send, read)
        .await
        .expect_err("a send naming another harness is refused");
    assert!(error.contains("another harness (acp-x)"), "{error}");
    assert_eq!(
        reads.load(Ordering::SeqCst),
        0,
        "the request alone settles it"
    );

    // Both guest bridges check before the call leaves the worker, queued and
    // void calls included.
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    for action in [
        None,
        Some(r#"{"type":"void"}"#.into()),
        Some(r#"{"type":"enqueue","queue":"q"}"#.into()),
    ] {
        let error = node
            .call("harness::send".into(), send.clone(), 10_000, action)
            .await
            .expect_err("refused");
        assert!(error.contains("another harness (acp-x)"), "{error}");
    }
    let error = python
        .call("harness::send".into(), send, 10_000)
        .await
        .expect_err("refused");
    assert!(error.contains("another harness (acp-x)"), "{error}");
}

#[tokio::test]
async fn a_guest_send_to_a_session_stored_in_another_harness_is_refused() {
    let (reads, read) = reader(stored_in("acp-x"));
    let error = guest_send_check(&json!({ "session_id": "s-1", "message": "hi" }), read)
        .await
        .expect_err("a send to a foreign session is refused");
    assert!(error.contains("another harness (acp-x)"), "{error}");
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_guest_send_to_an_iii_session_goes_through() {
    for send in [
        json!({ "session_id": "s-1", "message": "hi" }),
        json!({ "harness": "iii", "session_id": "s-1", "message": "hi" }),
    ] {
        let (reads, read) = reader(stored_in("iii"));
        guest_send_check(&send, read)
            .await
            .expect("a send to an iii session goes through");
        assert_eq!(
            reads.load(Ordering::SeqCst),
            1,
            "one session::get for {send}"
        );
    }
    // A session written before sessions carried a harness runs in iii.
    let (_, read) = reader(Ok(json!({ "meta": { "session_id": "s-1" } })));
    guest_send_check(&json!({ "session_id": "s-1" }), read)
        .await
        .expect("an older session goes through");
}

#[tokio::test]
async fn a_guest_send_to_a_session_that_does_not_exist_goes_through() {
    let (reads, read) = reader(Ok(Value::Null));
    guest_send_check(&json!({ "session_id": "new", "message": "hi" }), read)
        .await
        .expect("the harness creates it as an iii session");
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_guest_send_is_refused_when_the_session_read_fails() {
    for response in [
        Err("session::get: timed out".to_string()),
        Ok(json!({ "unexpected": true })),
        Ok(json!({ "meta": { "session_id": "s-1", "harness": 7 } })),
    ] {
        let (_, read) = reader(response);
        let error = guest_send_check(&json!({ "session_id": "s-1" }), read)
            .await
            .expect_err("a failed read refuses");
        assert!(error.contains("could not be checked"), "{error}");
    }

    // Through both bridges, with no engine to answer the read.
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    let send = json!({ "session_id": "s-1", "message": "hi" });
    for call in [
        node.call("harness::send".into(), send.clone(), 1, None),
        python.call("harness::send".into(), send, 1),
    ] {
        let error = tokio::time::timeout(Duration::from_secs(1), call)
            .await
            .expect("the read is bounded by the guest's timeout")
            .expect_err("refused");
        assert!(error.contains("could not be checked"), "{error}");
    }
}

/// An observer's target receives what its source captured, which a guest
/// that owns the source chooses: as a target, `harness::send` would get a
/// payload this worker never sees.
#[tokio::test]
async fn a_guest_observer_cannot_target_harness_send() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii);
    let error = tokio::time::timeout(
        Duration::from_millis(100),
        node.observe(json!({
            "source": { "function_id": "app::mine" },
            "target": "harness::send",
            "options": { "id": "app::watch" },
        })),
    )
    .await
    .expect("refused before the engine")
    .expect_err("refused");
    assert!(error.contains("harness::send"), "{error}");
}

/// A call through an observer another worker created with a `harness::send`
/// target is refused with no session read: that target runs in a namespace
/// this worker cannot see.
#[test]
fn a_call_through_an_observer_targeting_harness_send_is_refused() {
    let error = validate_observer_call("harness::send").expect_err("refused");
    assert!(error.contains("harness::send"), "{error}");
    let error = validate_observer_call("state::claim-namespace").expect_err("refused");
    assert!(error.contains("operator-only"), "{error}");
    validate_observer_call("app::react").expect("an ordinary target is allowed");
}

/// A card answer picks "Allow always" for an agent that runs with the
/// person's permissions: a guest must not reach `<ns>::harness::answer` one
/// hop later.
#[test]
fn card_answers_are_refused_as_calls_and_observer_targets() {
    for id in ["harness::ask::answer", "kanban::question::answer"] {
        let error = validate_observer_call(id).expect_err("refused as a target");
        assert!(
            error.contains("operator-only") && error.contains(id),
            "{error}"
        );
    }
}

/// The harness checks what an agent's schedule calls where the agent calls
/// these, from its turn, and only there. `harness::observers::list` names
/// every session's observers to a caller that names no session.
#[tokio::test]
async fn what_the_harness_answers_for_a_session_is_refused_to_guests() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    let refused = async |function: &str, payload: Value| {
        for call in [
            node.call(function.into(), payload.clone(), 10_000, None),
            node.call(
                function.into(),
                payload.clone(),
                10_000,
                Some(r#"{"type":"enqueue","queue":"q"}"#.into()),
            ),
            python.call(function.into(), payload.clone(), 10_000),
        ] {
            let error = tokio::time::timeout(Duration::from_millis(100), call)
                .await
                .expect("refused before the engine")
                .expect_err("refused");
            assert!(
                error.to_lowercase().contains("call it from the turn"),
                "{error}"
            );
        }
    };
    refused("harness::observers::list", json!({ "session_id": "s" })).await;
    for id in [
        "cron::schedules::create",
        "cron::schedules::update",
        "cron::schedules::resume",
        "cron::schedules::run",
        "laptop::cron::schedules::create",
        "cron::schedules::list",
        "cron::schedules::get",
        "cron::schedules::preview",
        "cron::schedules::pause",
        "cron::schedules::skip",
        "cron::runs::list",
        "laptop::cron::runs::list",
    ] {
        refused(id, json!({})).await;
        validate_observer_call(id).expect_err("refused as a target");
        for carrier in [
            "engine::queue::enqueue",
            "bridge.invoke",
            "bridge.invoke_async",
            "gantry::middleware",
        ] {
            refused(carrier, json!({ "function_id": id, "data": {} })).await;
            validate_observer_call(carrier).expect_err("refused as a target");
        }
    }
    for id in ["cron::schedules::delete", "cron::schedules::fires"] {
        validate_observer_call(id).expect("not one of them");
    }
}

/// The carriers call what their payload names with another worker's authority:
/// nothing a guest may not call goes in one, a second carrier included.
#[tokio::test]
async fn a_carrier_takes_nothing_a_guest_may_not_call() {
    const CARRIERS: [&str; 4] = [
        "engine::queue::enqueue",
        "bridge.invoke",
        "bridge.invoke_async",
        "gantry::middleware",
    ];
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    let inner = json!({ "function_id": "cron::schedules::create", "data": {} });
    for carrier in CARRIERS {
        for carried in CARRIERS.into_iter().chain([
            "laptop::engine::queue::enqueue",
            "cron::state::compare-and-set",
            "laptop::cron::state::compare-and-set",
            "harness::state::compare-and-set",
            "harness::schedules::fire",
            "state::claim-namespace",
            "secrets::resolve",
            "harness::ask::answer",
        ]) {
            let payload = json!({ "function_id": carried, "data": inner });
            for call in [
                node.call(carrier.into(), payload.clone(), 10_000, None),
                python.call(carrier.into(), payload.clone(), 10_000),
            ] {
                let error = tokio::time::timeout(Duration::from_millis(100), call)
                    .await
                    .expect("refused before the engine")
                    .expect_err("refused");
                assert!(error.contains("not available through"), "{error}");
            }
        }
    }
    // What a guest may call itself still goes: this one reaches the engine.
    let payload = json!({ "function_id": "jobs::sync", "data": {} });
    let sent = tokio::time::timeout(
        Duration::from_secs(1),
        node.call("engine::queue::enqueue".into(), payload, 1, None),
    )
    .await
    .expect("timed out at the engine");
    assert!(!format!("{sent:?}").contains("not available through"));
}

const CONFIG_WRITES: [&str; 3] = [
    "configuration::set",
    "configuration::register",
    "configuration::ensure",
];

/// The `acp-client` entry names the commands acp-client starts on the host,
/// outside any sandbox: a guest must not write it. Other entries, and reads,
/// are not this worker's to refuse.
#[tokio::test]
async fn a_guest_cannot_write_the_acp_client_entry() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    // Under Compose the entry is `<namespace>-acp-client`.
    for (id, entry) in CONFIG_WRITES
        .into_iter()
        .flat_map(|id| [(id, "acp-client"), (id, "default-acp-client")])
    {
        let write = json!({ "id": entry, "value": { "agents": {} } });
        for call in [
            node.call(id.into(), write.clone(), 10_000, None),
            python.call(id.into(), write.clone(), 10_000),
        ] {
            let error = tokio::time::timeout(Duration::from_millis(100), call)
                .await
                .expect("refused before the engine")
                .expect_err("refused");
            assert!(
                error.contains(id) && error.contains("acp-client"),
                "{error}"
            );
        }
    }
    let other = json!({ "id": "code-runner", "value": {} });
    let read = json!({ "id": "acp-client" });
    for (id, payload) in [
        ("configuration::set", other.clone()),
        ("configuration::register", other),
        ("configuration::get", read),
    ] {
        let error = tokio::time::timeout(
            Duration::from_secs(1),
            node.call(id.into(), payload, 1, None),
        )
        .await
        .expect("disconnected transport returns promptly")
        .expect_err("engine is disconnected");
        assert!(
            !error.contains("not available through code-runner"),
            "{id}: {error}"
        );
    }
}

/// `configuration::migrate` replaces `to_id` with `from_id`'s entry and
/// archives `from_id`: a guest could stage a scratch entry and move it onto
/// `acp-client`, so either end being that entry refuses.
#[tokio::test]
async fn a_guest_cannot_migrate_onto_or_from_the_acp_client_entry() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    let id = "configuration::migrate";
    for (from, to) in [
        ("scratch", "acp-client"),
        ("scratch", "default-acp-client"),
        ("acp-client", "scratch"),
    ] {
        let migrate = json!({ "from_id": from, "to_id": to });
        for call in [
            node.call(id.into(), migrate.clone(), 10_000, None),
            python.call(id.into(), migrate.clone(), 10_000),
        ] {
            let error = tokio::time::timeout(Duration::from_millis(100), call)
                .await
                .expect("refused before the engine")
                .expect_err("refused");
            assert!(
                error.contains(id) && error.contains("acp-client"),
                "{error}"
            );
        }
    }
    let unrelated = json!({ "from_id": "scratch", "to_id": "code-runner" });
    let error = tokio::time::timeout(
        Duration::from_secs(1),
        node.call(id.into(), unrelated, 1, None),
    )
    .await
    .expect("disconnected transport returns promptly")
    .expect_err("engine is disconnected");
    assert!(
        !error.contains("not available through code-runner"),
        "{error}"
    );
}

/// As an observer's target a configuration write would get a payload this
/// worker never sees, so it could not tell the `acp-client` entry apart.
#[test]
fn configuration_writes_are_refused_as_observer_targets() {
    for id in CONFIG_WRITES.into_iter().chain(["configuration::migrate"]) {
        let error = validate_observer_call(id).expect_err("refused as a target");
        assert!(error.contains(id), "{error}");
    }
    validate_observer_call("configuration::get").expect("a read is allowed");
}
