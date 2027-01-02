//! Exercise the production host bridges, with no connected engine: denials
//! must happen before a guest's request can cross the worker boundary.
//! A guest's `harness::send` also reads the target session's harness, which
//! `guest_send_check` takes as a reader the tests answer.
use code_runner::agent_dispatch::{guest_send_check, validate_observer_call, without_person_only};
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
    "provider::github-copilot::login::start",
    "provider::claude-code::auth::status",
    "provider::antigravity::accounts::list",
    "provider::elevenlabs::check",
    "router::provider::resolve",
    "router::provider::register",
    "router::provider::update_credential",
    "router::provider::check",
    "tmux::accounts::add",
    "app::accounts::credential",
    "claude::auth::status",
    "pi::auth::status",
    "auth::get_token",
    "auth::set_token",
    "oauth::openai-codex::refresh",
    "database::testConnection",
    "database::saveConnection",
    "database::deleteConnection",
    "database::getConnection",
    "storage::testBucket",
    "storage::saveBucket",
    "storage::deleteBucket",
    "storage::getBucket",
    "storage::readForMessage",
    "voice::choices::check",
    "voice::choices::set",
    "voice::choices::remove",
    "voice::voices::sample",
    "identity::token",
    "identity::member::invite",
    "identity-iii-cloud::token",
    "mesh::join::token",
    "tailscale::keys::create",
    "configuration::get",
    "configuration::set",
    "configuration::register",
    "configuration::ensure",
    "configuration::migrate",
    "canvas::settings",
    "computer::journal::keep",
    "github::setup::enable-http-listener",
    "github::setup::enable-webhooks",
    "memory::local-only",
    "fp::pipe",
    "fp::batch",
    "engine::queue::enqueue",
    "queue::replace",
    "bridge.invoke",
    "bridge.invoke_async",
    "mcp-server::handler",
    "gantry::middleware",
    // On whichever machine.
    "laptop::fp::pipe",
    "laptop::bridge.invoke",
    "laptop::mcp-server::handler",
    "laptop::gantry::middleware",
    "sandbox-code-runner::run",
    "sandbox-code-runner::register_function",
    "cron::schedules::create",
    "cron::schedules::update",
    "cron::schedules::list",
    "cron::schedules::get",
    "cron::schedules::fires",
    "cron::schedules::preview",
    "cron::schedules::pause",
    "cron::schedules::resume",
    "cron::schedules::skip",
    "cron::schedules::run",
    "cron::schedules::delete",
    "cron::schedules::options",
    "cron::schedules::agents",
    "cron::schedules::future-operation",
    "cron::runs::list",
    "cron::runs::future-operation",
    "cron::state::get",
    "cron::state::list",
    "cron::state::compare-and-set",
    "harness::state::get",
    "harness::state::compare-and-set",
    "state::claim-namespace",
    "engine::observers::dispose",
    "engine::workers::register",
    "mcp-client::servers::approve",
    "mcp-client::login::start",
    "acp-client::agents::probe",
    "acp-client::sessions::preview",
    "claude-code::sessions::list",
    "claude-code::on-session-deleted",
    "provider::claude-code::install",
    "provider::claude-code::install::status",
    "acp-x::harness::turn",
    "acp-x::harness::cancel",
    "acp-x::harness::answer",
    "acp-x::harness::steer",
    "claude-code::harness::steer",
    "claude-code::background::list",
    "claude-code::background::read",
    "claude-code::background::stop",
    "harness::resume",
    "harness::resume::get",
    "claude-code::background::on-changed",
    "acp-x::background::stop",
    "iii::background::list",
    "iii::background::stop",
    "harness::background::on-job-changed",
    "shell::background::list",
    "shell::background::read",
    "shell::background::stop",
    "shell::background::on-changed",
    "shell::kill-session-jobs",
    "laptop::shell::kill-session-jobs",
    "acp-x::harness::options::get",
    "acp-x::harness::options::set",
    "acp-x::harness::options::reset",
    "acp-x::harness::options::on-changed",
    "acp-x::harness::release",
    "acp-x::harness::adopt",
    "acp-x::harness::sessions",
    "ade::conversations::import",
    "ade::conversations::attach",
    "harness::switch",
    "harness::stop_and_hold",
    "harness::resume_queued",
    "harness::send_queued",
    "harness::hold_queued",
    "harness::repick_queued",
    "session::set-harness",
    "session::append",
    "session::append-many",
    "session::update-message",
    "session::set-meta",
    "session::patch-meta",
    "session::set-active-leaf",
    "session::set-status",
    "session::delete",
    "session::fork",
    "session::upload-finish",
    "session::store::put-entry",
    "session::store::get-meta",
    "session::store::on-events",
    "session::future-operation",
    "harness::compact",
    "harness::handoff::render",
    "harness::handoff::later",
    "harness::turn::report",
    "harness::ask::open",
    "harness::ask::answer",
    "harness::ask::list",
    "harness::ask::dismiss",
    "harness::ask::settle",
    "harness::ask::withdraw",
    "harness::on-ask",
    "harness::on-ask-settled",
    "harness::on-needs-you",
    "harness::needs-you::list",
    "harness::function::call",
    "harness::function::resolve",
    "harness::hook::on-pre-call",
    "harness::projects::list",
    "harness::projects::update",
    "harness::chat-settings::set",
    "harness::filesystem::grant",
    "harness::filesystem::revoke",
    "harness::link",
    "harness::link-card",
    "harness::unlink",
    "harness::tell",
    "harness::peers",
    "harness::budget::raise",
    "harness::observe",
    "harness::unobserve",
    "harness::observers::list",
    "harness::observers::dispose",
    "harness::observer::deliver",
    "harness::accounts::set_default",
    "harness::side-chat::said",
    "harness::spawn",
    "harness::retry",
    "harness::unqueue",
    "harness::edit_queued",
    "harness::move_queued",
    "harness::teardown",
    "harness::child-report",
    "harness::agent-named",
    "harness::regenerate-title",
    "harness::context-widgets",
    "laptop::mcp-server::handler",
    "harness::chat-key::register",
    "harness::chat-key::revoke",
    "harness::chat-key::check",
    "harness::delete-session-tree",
    "kanban::question::answer",
    "kanban::question::on-ask",
    "kanban::question::on-ask-settled",
    "kanban::project::agents",
    "kanban::milestone::complete",
    "kanban::milestone::reopen",
    "kanban::milestone::delete",
    "kanban::board::rekey",
    "kanban::inbox::read",
    "kanban::member::invite",
    "kanban::member::remove",
    "kanban::backup::create",
    "kanban::backup::restore",
    "kanban::on-team-change",
    "kanban::team::setup",
    "kanban::team::join",
    "kanban::team::leave",
    "kanban::team::share",
    "kanban::team::call",
    "kanban::working::on-status-changed",
    "kanban::working::on-turn-completed",
    "harness::limits::check",
    "harness::limits::get",
    "harness::limits::always",
    "harness::limits::forget",
    "harness::usage-limits::list",
    "harness::usage-limits::check",
    "harness::usage-limits::carry-on",
    "harness::usage-limits::dont-wait",
    "harness::outside::call",
    "harness::outside::judge",
    "harness::outside::asked",
    "harness::outside::answer",
    "widget::call",
    "widget::feed",
    "widget::native-ui",
    "cockpit::widgets::open",
    "cockpit::widgets::read",
    "cockpit::widgets::remove",
    "cockpit::widgets::write",
    "cockpit::open",
    "cockpit::here",
    "cockpit::on-open",
    "cockpit::something-new",
    "approval::let-through",
    "approval::resolve",
    "approval::set-mode",
    "approval::approve-always",
    "approval::list-pending",
    "approval::get-settings",
    "approval::on-pending-created",
    "telegram-bot::webhook",
    "telegram-bot::on-pending-created",
    "telegram-bot::on-pending-resolved",
    "slack::interactions",
    "slack::on-pending-created",
    "slack::on-pending-resolved",
    "control-plane::overview",
    "control-plane::needs-you::list",
    "workflow::objective::raise",
    "voice::talk::options",
    "voice::talk::start",
    "cockpit::dashboard::chat::get",
    "cockpit::dashboard::chat::set",
    "cockpit::dashboard::import",
    "cockpit::dashboard::here",
    "cockpit::context::set",
    "cockpit::state::get",
    "home::chat::get",
    "home::chat::set",
    "home::chat::talk",
    "home::state::get",
    "home::state::compare-and-set",
    "palette::picked",
    "home::import",
    "home::here",
    "home::on-engine-change",
    "home::on-session-deleted",
    "iii-cloud::handoff",
    "iii-cloud::handoff::reach",
    "iii-cloud::handoff::bind",
    "iii-cloud::handoff::stop",
    "iii-cloud::agent::send",
    "iii-cloud::agent::answer",
    "iii-cloud::deploy",
    "iii-cloud::promote",
    "iii-cloud::api::write",
    "iii-cloud::values::save",
    "iii-cloud::secret::provide",
    "iii-cloud::secret::generate",
    "iii-cloud::clone",
    "iii-cloud::folders",
    "secrets::resolve",
    "secrets::set",
    "secrets::compare-and-set",
    "secrets::access",
    "secrets::delete",
    "secrets::import",
    "secrets::on-config-change",
    "secrets::on-changed",
    "secrets::future-operation",
    // A name with a machine in front is read as the harness reads it.
    "laptop::secrets::resolve",
    "laptop::secrets::form::fill",
    "laptop::secrets::list::secrets::resolve",
];

async fn denied<T: std::fmt::Debug>(
    target: &str,
    call: impl std::future::Future<Output = Result<T, String>>,
) {
    let error = tokio::time::timeout(Duration::from_millis(100), call)
        .await
        .unwrap_or_else(|_| panic!("{target} must not wait on the engine"))
        .expect_err(target);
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

/// What the harness bars for agents, which its own test writes down, is barred here too.
#[tokio::test]
async fn what_agents_never_call_no_script_calls() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    let barred = include_str!("../../harness/tests/golden/agents-never-call.txt");
    assert!(barred.lines().count() > 50);
    for target in barred.lines() {
        denied(target, node.call(target.into(), json!({}), 10_000, None)).await;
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

/// An observer's metadata is the metadata of its target's call, where the shell
/// worker, cron and others read whose session the call is for: a guest that wrote
/// it would speak for any conversation.
#[tokio::test]
async fn a_guest_observer_cannot_carry_the_harness_s_marks() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii);
    let observe = |metadata: Value| {
        node.observe(json!({
            "source": { "function_id": "app::source" },
            "target": "shell::exec_bg",
            "options": { "metadata": metadata },
        }))
    };
    for (mark, metadata) in [
        ("__harness_session", json!({ "__harness_session": "s_1" })),
        (
            "__harness_session",
            json!({ "a": 1, "__harness_session": null }),
        ),
        ("__HARNESS_Session", json!({ "__HARNESS_Session": "s_1" })),
        (" __harness_session", json!({ " __harness_session": "s_1" })),
        (
            "__harness_schedule_checked",
            json!({ "__harness_schedule_checked": true }),
        ),
        ("__binding", json!({ "__binding": "b_1" })),
        (
            "__harness_session",
            json!({ "a": [0, { "b": { "__harness_session": "s_1" } }] }),
        ),
        ("__harness_session", json!([{ "__harness_session": "s_1" }])),
    ] {
        let error = observe(metadata.clone()).await.expect_err("refused");
        assert!(
            error.starts_with(&format!("`{mark}` in an observer's metadata")),
            "{metadata}: {error}"
        );
    }
    // The mark is the harness's own.
    let harness = include_str!("../../harness/src/clients/engine.rs");
    assert!(harness.contains(r#"pub const SESSION_STAMP: &str = "__harness_session";"#));
    // Its own metadata still goes through.
    let own = json!({ "owner": "app", "note": "__harness_session", "harness_session": 1 });
    for (n, metadata) in [own, Value::Null, json!("__harness_session")]
        .into_iter()
        .enumerate()
    {
        let id = observe(metadata.clone()).await;
        assert!(id.is_ok(), "{n} {metadata}: {id:?}");
    }
}

#[tokio::test]
async fn ordinary_calls_still_reach_the_transport() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    let own = json!({ "scope": "code-runner", "key": "k", "value": 1 });
    for target in [
        "state::get",
        "state::set",
        "state::update",
        "state::delete",
        "state::compare-and-set",
        "configuration::list",
        "configuration::schema",
        "identity::team::get",
        "identity::servers::list",
        "workflow::status",
        "kanban::question::list",
        "telegram-bot::notify",
        "slack::chat::post-message",
        "database::query",
        "engine::functions::info",
        "harness::chat-settings::get",
        "harness::filesystem::grants",
        "harness::status",
        "router::complete",
        "router::provider::list",
        "storage::getObject",
        "provider::openai-codex::stream",
        "provider::openai-codex::authenticate",
        "provider-openai-codex::state-info",
        "secrets::list",
        "secrets::get",
        "secrets::status",
        "secrets::detect",
        "laptop::secrets::list",
        "laptop::secrets::get",
        "laptop::secrets::status",
        "laptop::secrets::detect",
        "session::get",
        "session::list",
        "session::messages",
        "session::read-attachment",
        "session::search",
        "session::mention::get",
        "voice::voices::list",
        "cockpit::dashboard::look",
        "cockpit::dashboard::apply",
        "cockpit::context::get",
        "home::look",
        "home::apply",
        "gantry::verify",
        "acme-gantry::middleware",
        "acme-mcp-server::handler",
    ] {
        for call in [
            node.call(target.into(), own.clone(), 1, None),
            python.call(target.into(), own.clone(), 1),
        ] {
            let error = tokio::time::timeout(Duration::from_secs(1), call)
                .await
                .expect("disconnected transport returns promptly")
                .expect_err("engine is disconnected");
            assert!(
                !error.contains("not available through code-runner"),
                "{target}: {error}"
            );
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

/// The harness also reads a send's fields by position, where the check by name
/// finds neither the harness nor the session.
#[tokio::test]
async fn a_guest_send_without_named_fields_is_refused() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    for send in [json!(["s-1", "hi"]), json!("hi"), Value::Null] {
        let (reads, read) = reader(stored_in("iii"));
        let error = guest_send_check(&send, read).await.expect_err("refused");
        assert!(error.contains("by name"), "{send}: {error}");
        assert_eq!(reads.load(Ordering::SeqCst), 0);
        for call in [
            node.call("harness::send".into(), send.clone(), 10_000, None),
            python.call("harness::send".into(), send.clone(), 10_000),
        ] {
            let error = tokio::time::timeout(Duration::from_millis(100), call)
                .await
                .expect("refused before the engine")
                .expect_err("refused");
            assert!(error.contains("by name"), "{send}: {error}");
        }
    }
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

/// A question card is the person's, but a turn's end is an event a guest may
/// still react to, as it may to the harness's timer, a session's events and
/// cron's.
#[tokio::test]
async fn a_guest_still_observes_a_turns_end_the_timer_and_the_events_of_sessions_and_cron() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii);
    for source in [
        "harness::on-turn-completed",
        "harness::on-timer",
        "session::on-message-added",
        "session::on-status-changed",
        "cron::on-tick",
        "cron::on-run",
        "cron::on-schedule-changed",
    ] {
        let observed = node.observe(json!({
            "source": { "function_id": source },
            "target": "app::react",
            "options": { "id": format!("app::{source}") },
        }));
        // Accepted, it waits for the engine; a refusal comes at once.
        if let Ok(answer) = tokio::time::timeout(Duration::from_millis(100), observed).await {
            assert!(answer.is_ok(), "{source}: {answer:?}");
        }
    }
}

/// Who observes a harness event believes what it carries, so a guest calls
/// none, directly or as an observer's target.
#[tokio::test]
async fn a_guest_calls_no_harness_event() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    for event in [
        "harness::on-turn-completed",
        "harness::on-timer",
        "harness::on-session-deleted",
        "harness::on-config-change",
    ] {
        denied(event, node.call(event.into(), json!({}), 10_000, None)).await;
        denied(event, python.call(event.into(), json!({}), 10_000)).await;
        denied(
            event,
            node.observe(json!({
                "source": { "function_id": "state::on-changed" },
                "target": event,
                "options": { "id": "app::watch" },
            })),
        )
        .await;
        let error = validate_observer_call(event).expect_err("refused as a target");
        assert!(error.contains("operator-only"), "{error}");
    }
}

/// Workers keep their records in scopes of the public state functions, and take
/// what they read there for their own.
#[tokio::test]
async fn a_guest_writes_state_only_in_the_scope_for_scripts() {
    let iii = Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
    let node = IIIEngine::new(iii.clone());
    let python = IIIBridge::new(iii);
    for id in [
        "state::set",
        "state::update",
        "state::delete",
        "state::compare-and-set",
    ] {
        for payload in [
            json!({ "scope": "approval_settings", "key": "s", "value": {} }),
            json!({ "scope": "approval_pending", "key": "s/c", "value": {} }),
            json!({ "scope": "harness_turn", "key": "s", "value": {} }),
            json!({ "scope": "harness_filesystem_grants", "key": "s", "value": {} }),
            json!({ "scope": "slack", "key": "k", "value": {} }),
            json!({ "scope": "telegram-bot", "key": "k", "value": {} }),
            json!({ "scope": "workflow_run", "key": "k", "value": {} }),
            json!({ "scope": "app", "key": "k", "value": {} }),
            json!({ "scope": "code-runner::app", "key": "k", "value": {} }),
            // The state worker also reads its fields by position.
            json!(["code-runner", "s", {}]),
            json!({ "key": "s", "value": {} }),
            Value::Null,
        ] {
            for call in [
                node.call(id.into(), payload.clone(), 10_000, None),
                node.call(
                    id.into(),
                    payload.clone(),
                    10_000,
                    Some(r#"{"type":"enqueue","queue":"q"}"#.into()),
                ),
                python.call(id.into(), payload.clone(), 10_000),
            ] {
                let error = tokio::time::timeout(Duration::from_millis(100), call)
                    .await
                    .expect("refused before the engine")
                    .expect_err("refused");
                assert!(
                    error.contains(id) && error.contains("scope"),
                    "{payload}: {error}"
                );
            }
        }
        // As a target it gets a scope this worker never sees.
        let error = validate_observer_call(id).expect_err("refused as a target");
        assert!(error.contains(id) && error.contains("scope"), "{error}");
    }
    validate_observer_call("state::get").expect("a read is allowed");
}

/// Prevents: a message that waits for the person's answer read by a script
/// before they give it.
#[test]
fn a_session_read_has_no_entry_only_the_person_sees() {
    let card = json!({ "entry_id": "e_1", "origin": { "person_only": true } });
    let said = json!({ "entry_id": "e_2" });
    let page = json!({ "messages": [card, said], "has_more": false });
    assert_eq!(
        without_person_only("session::messages-tail", page.clone()),
        json!({ "messages": [said], "has_more": false })
    );
    assert_eq!(without_person_only("shop::list", page.clone()), page);
    let one = |entry: &Value| json!({ "entry": entry });
    assert_eq!(
        without_person_only("session::get-message", one(&card)),
        Value::Null
    );
    assert_eq!(
        without_person_only("session::get-message", one(&said)),
        one(&said)
    );
}
