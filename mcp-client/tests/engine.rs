//! Calls that wait for a person, across a real engine: how the chat a call
//! came from reaches this worker, that the form is listed and answered through
//! the registered functions, what `mcp-client::on-forms-changed` and
//! `harness::send` carry, and what a function named in `answer_first` settles
//! before all that. Connects to `III_ENGINE_WS_URL`; skips when it is
//! unset or no engine answers there, and fails instead with
//! `III_E2E_REQUIRE=1`.
//!
//! The engine must be the test's own: the vault and the harness are stand-ins
//! registered here, so it runs neither `secrets` nor `harness`, nor another
//! `mcp-client`.
//!
//! One test: the worker's functions have one host per engine, so the checks
//! share one registration.

mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, Capture, Error, IIIClient, InitOptions, RegisterFunction, Source, register_worker,
};
use mcp_client::functions::{
    self, ANSWER_FIRST_APPROVE, ANSWER_FIRST_GET, FORMS_ANSWER, FORMS_LIST, ON_FORMS_CHANGED,
};
use mcp_client::host::EngineHost;
use mcp_client::server::{Manager, ManagerOptions, State, Timings};
use opentelemetry::baggage::BaggageExt;
use opentelemetry::context::FutureExt;
use opentelemetry::{Context, KeyValue};
use serde_json::{Value, json};
use support::mcp_mock::McpMock;
use support::{apply, fast_timings, server, tool};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

const SEND: &str = "mcp::srv::send_message";
const ON_FORM_TARGET: &str = "mcp-client-engine-test::on-form";
const POLICY: &str = "mcp-client-engine-test::policy";
const HARNESS_SEND: &str = "harness::send";
const VAULT_READ: &str = "secrets::resolve";
const VAULT_SWAP: &str = "secrets::compare-and-set";
const WAIT: Duration = Duration::from_secs(15);

/// The engine to test against; `None` (skip) when `III_ENGINE_WS_URL` names
/// none. There is no default: the usual port is somebody's own engine.
fn ws_url() -> Option<String> {
    let url = std::env::var("III_ENGINE_WS_URL").ok();
    let url = url.filter(|url| !url.is_empty());
    if url.is_none() {
        assert!(
            std::env::var("III_E2E_REQUIRE").as_deref() != Ok("1"),
            "III_E2E_REQUIRE=1 but III_ENGINE_WS_URL names no engine"
        );
        eprintln!("skipping: III_ENGINE_WS_URL names no engine to test against");
    }
    url
}

/// A client named `name` once the engine answers, or `None` (skip) when it
/// never does. Each client of the process needs its own name: the engine
/// holds a worker name for one live connection.
async fn connect(url: &str, name: &str) -> Option<Arc<IIIClient>> {
    let metadata = WorkerMetadata {
        name: format!("{name}-{}", std::process::id()),
        ..WorkerMetadata::default()
    };
    let options = InitOptions {
        metadata: Some(metadata),
        ..InitOptions::default()
    };
    let iii = Arc::new(register_worker(url, options));
    for _ in 0..20 {
        let probe = CallRequest {
            timeout_ms: Some(800),
            ..CallRequest::new("engine::workers::list", json!({}))
        };
        if iii.call(probe).await.is_ok() {
            return Some(iii);
        }
        sleep(Duration::from_millis(250)).await;
    }
    iii.shutdown_async().await;
    assert!(
        std::env::var("III_E2E_REQUIRE").as_deref() != Ok("1"),
        "III_E2E_REQUIRE=1 but no engine answers at {url}"
    );
    eprintln!("skipping: no iii engine at {url}");
    None
}

async fn call(iii: &IIIClient, id: &str, payload: Value) -> Value {
    let answer = iii.call(CallRequest::new(id, payload)).await;
    answer.unwrap_or_else(|error| panic!("{id}: {error}"))
}

/// Refuses an engine that already runs what this test stands in for: calls
/// meant for the real one would land here.
async fn is_ours_alone(iii: &IIIClient) {
    let request = json!({ "include_internal": true });
    let list = call(iii, "engine::functions::list", request).await;
    let functions = list["functions"].as_array().expect("a list of functions");
    for id in [HARNESS_SEND, VAULT_READ, VAULT_SWAP, FORMS_LIST] {
        assert!(
            functions.iter().all(|f| f["function_id"] != id),
            "`{id}` runs on this engine already: the test needs one of its own"
        );
    }
}

/// `engine::functions::info` for `id`, once the engine has it.
async fn info(iii: &IIIClient, id: &str) -> Value {
    timeout(WAIT, async {
        loop {
            let request = CallRequest::new("engine::functions::info", json!({ "function_id": id }));
            if let Ok(info) = iii.call(request).await {
                return info;
            }
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{id} never registered"))
}

async fn next(rx: &mut mpsc::UnboundedReceiver<Value>, what: &str) -> Value {
    timeout(WAIT, rx.recv())
        .await
        .unwrap_or_else(|_| panic!("no {what} arrived"))
        .expect("channel open")
}

/// A function `id` that forwards what it is called with.
fn forward_to_channel(iii: &IIIClient, id: &str) -> mpsc::UnboundedReceiver<Value> {
    let (tx, rx) = mpsc::unbounded_channel();
    iii.register_function(
        id,
        RegisterFunction::new(move |input: Value| {
            let _ = tx.send(input);
            Ok::<_, Error>(json!({}))
        }),
    );
    rx
}

/// The vault this worker keeps its approvals in.
fn stand_in_for_secrets(iii: &IIIClient) {
    let vault: Arc<Mutex<HashMap<String, String>>> = Arc::default();
    let held = vault.clone();
    iii.register_function(
        VAULT_READ,
        RegisterFunction::new(move |input: Value| {
            let name = input["ref"].as_str().unwrap_or_default();
            let name = name.trim_start_matches("secret://");
            match held.lock().unwrap().get(name) {
                Some(value) => Ok(json!({ "value": value })),
                None => Err(Error::Remote {
                    code: "SECRET_NOT_FOUND".into(),
                    message: "no such secret".into(),
                    stacktrace: None,
                }),
            }
        }),
    );
    iii.register_function(
        VAULT_SWAP,
        RegisterFunction::new(move |input: Value| {
            let name = input["name"].as_str().unwrap_or_default();
            let mut held = vault.lock().unwrap();
            let swapped = held.get(name).map(String::as_str) == input["expected"].as_str();
            if swapped {
                let value = input["value"].as_str().unwrap_or_default();
                held.insert(name.into(), value.into());
            }
            Ok::<_, Error>(json!({ "swapped": swapped }))
        }),
    );
}

/// The function named in `answer_first`: it gives the answer that is set, and
/// takes longer than it has while none is.
fn policy(iii: &IIIClient) -> (Arc<Mutex<Option<Value>>>, mpsc::UnboundedReceiver<Value>) {
    let says: Arc<Mutex<Option<Value>>> = Arc::default();
    let (tx, rx) = mpsc::unbounded_channel();
    let set = says.clone();
    iii.register_function(
        POLICY,
        RegisterFunction::new_async(move |input: Value| {
            let _ = tx.send(input);
            let says = set.lock().unwrap().clone();
            async move {
                match says {
                    Some(says) => Ok::<_, Error>(says),
                    None => {
                        sleep(Duration::from_secs(5)).await;
                        Ok(json!({ "action": "decline" }))
                    }
                }
            }
        }),
    );
    (says, rx)
}

/// The arguments of the held call. None of it may leave the worker but to
/// the MCP server.
fn arguments() -> Value {
    json!({ "to": "dana@example.com", "body": "private words" })
}

/// Where the harness says which chat a call is for.
#[derive(Clone, Copy, Debug)]
enum Chat {
    /// `__harness_session` in the call's metadata.
    Metadata(&'static str),
    /// `iii.session.id` in the baggage of the turn, and nothing on the call.
    Baggage(&'static str),
}

/// Calls the tool from `chat`; the error it must answer at once.
async fn call_from(iii: &IIIClient, chat: Chat) -> String {
    let request = CallRequest::new(SEND, arguments());
    let answered = match chat {
        Chat::Metadata(id) => {
            let stamped = request.metadata(json!({ "__harness_session": id }));
            iii.call(stamped).await
        }
        Chat::Baggage(id) => {
            let turn = Context::current_with_baggage(vec![KeyValue::new("iii.session.id", id)]);
            iii.call(request).with_context(turn).await
        }
    };
    answered
        .expect_err("a held call never looks done")
        .to_string()
}

/// All an event says: nothing of the arguments, the form or the chat.
fn event(id: &Value, change: &str) -> Value {
    json!({ "id": id, "server": "srv", "tool": "send_message", "change": change })
}

async fn calls(mock: &McpMock) -> Vec<Value> {
    let sent = mock.requests("tools/call").await;
    sent.into_iter().map(|b| b["params"].clone()).collect()
}

#[tokio::test]
async fn a_held_call_is_listed_answered_once_and_its_chat_hears_the_end() {
    let Some(url) = ws_url() else { return };
    let Some(worker) = connect(&url, "mcp-client-engine-test").await else {
        return;
    };
    let probe = connect(&url, "mcp-client-engine-test-probe")
        .await
        .expect("a second client connects");
    is_ours_alone(&probe).await;

    stand_in_for_secrets(&probe);
    let mut chats = forward_to_channel(&probe, HARNESS_SEND);
    for id in [VAULT_READ, VAULT_SWAP, HARNESS_SEND] {
        info(&worker, id).await;
    }

    // The worker's side, as main.rs builds it. reqwest panics building a
    // client when no rustls provider is installed.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let options = ManagerOptions {
        public_url: None,
        stdio_enabled: false,
        timings: Timings {
            call: WAIT,
            ..fast_timings()
        },
        worker_cwd: std::env::current_dir().unwrap(),
    };
    let manager = Manager::new(EngineHost::new(worker.clone()), options);
    functions::register_all(&worker, &manager);
    for id in [FORMS_LIST, FORMS_ANSWER] {
        info(&probe, id).await;
    }
    let event_function = info(&probe, ON_FORMS_CHANGED).await;
    assert_eq!(event_function["private"], true, "{event_function}");

    let mut forms = forward_to_channel(&probe, ON_FORM_TARGET);
    let observer = probe.observe(
        Source::function(ON_FORMS_CHANGED).capture([Capture::Output]),
        ON_FORM_TARGET,
    );
    timeout(WAIT, observer.ready())
        .await
        .expect("the observer becomes active")
        .expect("the observer is accepted");
    timeout(WAIT, async {
        while !worker.is_observed(ON_FORMS_CHANGED) {
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the worker sees the observer");

    let mock = McpMock::start().await;
    mock.stateless().await;
    mock.needs_approval("send_message").await;
    mock.tools(json!([tool("send_message")])).await;
    let sent = json!({"resultType": "complete", "content": [{"type": "text", "text": "sent"}]});
    mock.on_call("send_message", sent).await;
    let mut config = json!({"mcpServers": {"srv": {"type": "http", "url": mock.url()}}});
    apply(&manager, config.clone()).await;
    let ready = manager.wait_for("srv", State::Ready, WAIT).await;
    assert!(ready, "{}", server(&manager, "srv").await);
    info(&probe, SEND).await;

    for (round, chat) in [Chat::Metadata("s_metadata"), Chat::Baggage("s_baggage")]
        .into_iter()
        .enumerate()
    {
        let before = round * 2;
        let held = call_from(&probe, chat).await;
        assert!(
            held.contains("waiting_for_person: nothing was done yet"),
            "{chat:?}: {held}"
        );
        assert_eq!(calls(&mock).await.len(), before + 1, "{chat:?}");

        let list = call(&probe, FORMS_LIST, json!({})).await;
        assert_eq!(list["forms"].as_array().map(Vec::len), Some(1), "{list}");
        let form = &list["forms"][0];
        assert_eq!(form["server"], "srv", "{form}");
        assert_eq!(form["tool"], "send_message", "{form}");
        let field = &form["parts"][0]["fields"][0];
        assert_eq!(field["name"], "approval_choice", "{form}");
        assert_eq!(
            field["options"][0],
            json!({ "value": "ALLOW_ONCE", "label": "Allow once" })
        );

        let id = &form["id"];
        let opened = next(&mut forms, "opened event").await;
        assert_eq!(opened["output"], event(id, "opened"), "{chat:?}");
        assert!(chats.try_recv().is_err(), "told before it ended");

        let choice = json!({ "approval_choice": { "approval_choice": "ALLOW_ONCE" } });
        let answer = json!({ "id": id, "action": "accept", "content": choice });
        let done = call(&probe, FORMS_ANSWER, answer.clone()).await;
        assert_eq!(done["outcome"], "done", "{done}");
        assert_eq!(done["result"]["content"][0]["text"], "sent", "{done}");
        let again = call(&probe, FORMS_ANSWER, answer).await;
        assert_eq!(again["outcome"], "not_sent", "{again}");
        let sent = calls(&mock).await;
        assert_eq!(sent.len(), before + 2, "asked once, and run once");
        assert_eq!(sent[before + 1]["arguments"], arguments());
        assert!(sent[before + 1]["inputResponses"].is_object());

        let settled = next(&mut forms, "settled event").await;
        assert_eq!(settled["output"], event(id, "settled"), "{chat:?}");
        let list = call(&probe, FORMS_LIST, json!({})).await;
        assert_eq!(list, json!({ "forms": [] }));

        // The worker's own words, to the chat that called and no other.
        let told = next(&mut chats, "message to the chat").await;
        let (Chat::Metadata(session) | Chat::Baggage(session)) = chat;
        assert_eq!(told["session_id"], session, "{told}");
        assert_eq!(
            told["options"],
            json!({ "require_existing_session": true }),
            "{told}"
        );
        let text = told["message"].as_str().expect("a text");
        assert!(
            text.starts_with(&format!(
                "[notification] mcp-client: the form of `{SEND}` was answered and the call finished."
            )),
            "{text}"
        );
        for private in ["private words", "dana@example.com", "ALLOW_ONCE"] {
            assert!(!told.to_string().contains(private), "{told}");
        }
    }

    // One of each, and nothing after them.
    sleep(Duration::from_millis(500)).await;
    assert!(forms.try_recv().is_err(), "one more event arrived");
    assert!(chats.try_recv().is_err(), "a chat was told twice");

    // A function is asked first: across the engine, and only once the list is
    // approved there. It isn't registered yet.
    config["answer_first"] = json!([{
        "function_id": POLICY,
        "servers": ["srv"],
        "tools": ["send_message"],
        "may_answer": true,
        "timeout_ms": 1000
    }]);
    apply(&manager, config).await;
    let list = call(&probe, ANSWER_FIRST_GET, json!({})).await;
    assert_eq!(list["approved"], false, "{list}");
    let approve = json!({ "fingerprint": list["fingerprint"] });
    call(&probe, ANSWER_FIRST_APPROVE, approve).await;
    let list = call(&probe, ANSWER_FIRST_GET, json!({})).await;
    assert_eq!(list["approved"], true, "{list}");

    let chat = Chat::Metadata("s_first");
    let person_is_asked = async |why: &str| {
        let held = call_from(&probe, chat).await;
        assert!(held.contains("waiting_for_person"), "{why}: {held}");
        let list = call(&probe, FORMS_LIST, json!({})).await;
        assert_eq!(list["forms"].as_array().map(Vec::len), Some(1), "{why}");
        let answer = json!({ "id": list["forms"][0]["id"], "action": "decline" });
        call(&probe, FORMS_ANSWER, answer).await;
    };
    person_is_asked("the function is missing").await;
    let (says, mut asked) = policy(&probe);
    info(&worker, POLICY).await;
    person_is_asked("the function is late").await;
    let seen = next(&mut asked, "question to the function").await;
    assert_eq!(seen["server"], "srv", "{seen}");
    assert_eq!(seen["tool"], "send_message", "{seen}");
    assert_eq!(seen["parts"][0]["key"], "approval_choice", "{seen}");
    assert!(!seen.to_string().contains("private words"), "{seen}");

    *says.lock().unwrap() = Some(json!({ "action": "decline", "reason": "not today" }));
    let refused = call_from(&probe, chat).await;
    assert!(
        refused.contains(POLICY) && refused.contains("not today"),
        "{refused}"
    );
    let choice = json!({ "approval_choice": { "approval_choice": "ALLOW_ONCE" } });
    *says.lock().unwrap() = Some(json!({ "action": "accept", "content": choice }));
    let done = call(&probe, SEND, arguments()).await;
    assert_eq!(done["content"][0]["text"], "sent", "{done}");
    let list = call(&probe, FORMS_LIST, json!({})).await;
    assert_eq!(list, json!({ "forms": [] }), "no form opened for these two");

    observer.dispose().await.expect("dispose");
    manager.shutdown().await;
    probe.shutdown_async().await;
    worker.shutdown_async().await;
}
