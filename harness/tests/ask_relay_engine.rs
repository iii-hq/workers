//! `harness::ask::relay` against a real iii 0.28 engine: the engine stamps
//! the calling connection (`caller.worker_id`, `caller.worker_name`) on the
//! call, and only the connection that registered the card's
//! `<deliver_to>::harness::answer` may set its relay state. The provider's
//! own call is taken; a worker of another namespace that connects under the
//! provider's name, and a worker with another name, are refused.
//!
//! Skipped without an iii 0.28+ engine binary (`III_ENGINE_BIN_028`,
//! `III_ENGINE_BIN`, or `iiii` / `iii` on PATH). `III_TEST_ENGINE_PORT`
//! picks the engine's port.

#[path = "support/engine.rs"]
mod engine;

use engine::{isolated_engine_028, worker_options};

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{
    CallRequest, Capture, IIIClient, InitOptions, RegisterFunction, Source, register_worker,
};
use serde_json::{Value, json};
use tokio::sync::RwLock;

type Store = Arc<Mutex<BTreeMap<(String, String), Value>>>;

fn scope_key(data: &Value) -> (String, String) {
    (
        data["scope"].as_str().unwrap_or_default().to_owned(),
        data["key"].as_str().unwrap_or_default().to_owned(),
    )
}

/// State and session stubs: the harness's private accessors over one map,
/// and `session::get` naming every session.
async fn stub_backends(url: &str, store: &Store) -> IIIClient {
    let stub = register_worker(url, worker_options("relay-test-backends"));
    for id in ["harness::state::get", "state::get"] {
        let store = store.clone();
        stub.register_function(
            id,
            RegisterFunction::new(move |data: Value| {
                let value = store.lock().unwrap().get(&scope_key(&data)).cloned();
                Ok::<_, iii_sdk::Error>(value.unwrap_or(Value::Null))
            }),
        );
    }
    let set_store = store.clone();
    stub.register_function(
        "state::set",
        RegisterFunction::new(move |data: Value| {
            let key = scope_key(&data);
            set_store.lock().unwrap().insert(key, data["value"].clone());
            Ok::<_, iii_sdk::Error>(json!({}))
        }),
    );
    for id in ["harness::state::list", "state::list"] {
        let store = store.clone();
        stub.register_function(
            id,
            RegisterFunction::new(move |data: Value| {
                let scope = data["scope"].as_str().unwrap_or_default().to_owned();
                let values: Vec<Value> = store
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|((s, _), _)| *s == scope)
                    .map(|(_, value)| value.clone())
                    .collect();
                Ok::<_, iii_sdk::Error>(json!({ "values": values }))
            }),
        );
    }
    let cas_store = store.clone();
    stub.register_function(
        "harness::state::compare-and-set",
        RegisterFunction::new(move |data: Value| {
            let key = scope_key(&data);
            let mut store = cas_store.lock().unwrap();
            let current = store.get(&key).cloned().unwrap_or(Value::Null);
            if data.get("expected").unwrap_or(&Value::Null) != &current {
                return Ok::<_, iii_sdk::Error>(json!({ "swapped": false, "current": current }));
            }
            if data["value"].is_null() {
                store.remove(&key);
            } else {
                store.insert(key, data["value"].clone());
            }
            Ok(json!({ "swapped": true }))
        }),
    );
    stub.register_function(
        "session::get",
        RegisterFunction::new(|data: Value| {
            Ok::<_, iii_sdk::Error>(json!({ "meta": { "session_id": data["session_id"] } }))
        }),
    );
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("backends registered");
    stub
}

/// An answered `permfake` card, its answer delivered, as the harness
/// writes it (the store compares whole values).
fn answered_card() -> Value {
    let card = json!({
        "session_id": "s", "question_id": "q", "turn_id": "t",
        "questions": [{"header": "Permission", "question": "Run ls?",
            "options": [{"label": "Allow once"}, {"label": "Reject"}]}],
        "about": {"class": "security"}, "asked_at": 1, "on_expiry": "block",
        "state": "answered", "outcome": "answered", "settled_at": 2,
        "answers": [{"header": "Permission", "choice": "Allow once"}],
        "by": {"channel": "chat"}, "deliver_to": "permfake"
    });
    let entry: harness::ask_store::Entry = serde_json::from_value(card).unwrap();
    serde_json::to_value(entry).unwrap()
}

async fn relay_from(
    worker: &IIIClient,
    namespace: Option<&str>,
    state: &str,
) -> Result<Value, String> {
    let request = CallRequest {
        function_id: "harness::ask::relay".into(),
        payload: json!({"session_id": "s", "question_id": "q", "state": state}),
        action: None,
        timeout_ms: Some(10_000),
    };
    let result = match namespace {
        Some(namespace) => worker.call(request.namespace(namespace)).await,
        None => worker.call(request).await,
    };
    result.map_err(|error| error.to_string())
}

/// The harness's functions on the engine at `url`.
async fn harness_on(url: &str) -> Arc<IIIClient> {
    let iii = Arc::new(register_worker(url, worker_options("relay-test-harness")));
    let cfg = WorkerConfig {
        session_timeout_ms: 5_000,
        dispatch_timeout_ms: 5_000,
        ..WorkerConfig::default()
    };
    let deps = Arc::new(Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(cfg))),
        harness::discovery::new_cell(),
        harness::skills::new_cell(),
        TurnEvents::register(&iii),
        harness::hooks::HookRegistry::register(&iii),
    ));
    harness::functions::register_all(&iii, &deps);
    iii.wait_until_registered(Duration::from_secs(10))
        .await
        .expect("harness registered");
    iii
}

// Prevents: "Open terminal" running a command from a worker that only took
// the provider's name: the relay is checked against the connection the
// engine stamps, not a name a worker picks when it connects.
#[tokio::test]
async fn only_the_answer_functions_connection_relays_its_card() {
    let Some(engine) = isolated_engine_028().await else {
        eprintln!("skipped: no iii 0.28+ engine binary");
        return;
    };
    let store: Store = Arc::default();
    store
        .lock()
        .unwrap()
        .insert(("harness_ask".into(), "s/q".into()), answered_card());
    let _backends = stub_backends(&engine.url, &store).await;

    let iii = harness_on(&engine.url).await;

    // The provider: it registers the answer function.
    let provider = register_worker(&engine.url, worker_options("permfake-worker"));
    provider.register_function(
        "permfake::harness::answer",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!({ "delivered": true }))),
    );
    provider
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("provider registered");
    // The provider's name, in another namespace.
    let namesake = register_worker(
        &engine.url,
        InitOptions {
            namespace: Some("elsewhere".into()),
            ..worker_options("permfake-worker")
        },
    );
    namesake
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("namesake connected");
    let stranger = register_worker(&engine.url, worker_options("stranger-worker"));
    stranger
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stranger connected");

    for (who, worker, namespace) in [
        ("namesake", &namesake, Some("default")),
        ("stranger", &stranger, None),
    ] {
        let error = relay_from(worker, namespace, "applied").await.unwrap_err();
        assert!(error.contains("ask.relay_not_owner"), "{who}: {error}");
    }
    assert!(
        store.lock().unwrap()[&("harness_ask".into(), "s/q".into())]
            .get("relay")
            .is_none()
    );

    let entry = relay_from(&provider, None, "applied")
        .await
        .expect("the provider's own relay");
    assert_eq!(entry["relay"]["state"], "applied");
    assert_eq!(entry["relay"]["choice"], "Allow once");
    assert_eq!(
        store.lock().unwrap()[&("harness_ask".into(), "s/q".into())]["relay"]["state"],
        "applied"
    );

    provider.shutdown_async().await;
    namesake.shutdown_async().await;
    stranger.shutdown_async().await;
    iii.shutdown_async().await;
}

// Prevents: the machine's history leaving out, without saying it, what the
// person allowed or denied on an agent's own card, in the Chat or in the
// agent's terminal: no surface but the harness knows of either.
#[tokio::test]
async fn what_a_person_decides_on_an_agents_card_is_told_to_the_control_plane() {
    let Some(engine) = isolated_engine_028().await else {
        eprintln!("skipped: no iii 0.28+ engine binary");
        return;
    };
    let store: Store = Arc::default();
    for question in ["allow", "deny", "older", "left", "terminal", "closed"] {
        let mut card = answered_card();
        for field in ["outcome", "settled_at", "answers", "by"] {
            card.as_object_mut().unwrap().remove(field);
        }
        card["question_id"] = json!(question);
        card["state"] = json!("open");
        card["permission"] = json!({ "v": 2, "plain": "SECRET ls" });
        let entry: harness::ask_store::Entry = serde_json::from_value(card).unwrap();
        store.lock().unwrap().insert(
            ("harness_ask".into(), format!("s/{question}")),
            serde_json::to_value(entry).unwrap(),
        );
    }
    let _backends = stub_backends(&engine.url, &store).await;
    let iii = harness_on(&engine.url).await;

    let provider = register_worker(&engine.url, worker_options("permfake-worker"));
    provider.register_function(
        "permfake::harness::answer",
        RegisterFunction::new(|asked: Value| {
            // The worker reads the answer: the options and their names are its own.
            let said = match asked["question_id"].as_str() {
                Some("older") => json!({ "delivered": true }),
                Some(decision) => json!({ "delivered": true, "decision": decision }),
                None => json!({ "delivered": false }),
            };
            Ok::<_, iii_sdk::Error>(said)
        }),
    );
    // The control plane: what the harness's activity provider tells.
    let told: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = told.clone();
    provider.register_function(
        "permfake::told",
        RegisterFunction::new(move |event: Value| {
            log.lock().unwrap().push(event["output"].clone());
            Ok::<_, iii_sdk::Error>(json!({}))
        }),
    );
    let events = "harness::activities::on-changed";
    let observer = provider.observe(
        Source::function(events).capture([Capture::Output]),
        "permfake::told",
    );
    observer.ready().await.expect("the events are observed");
    for _ in 0..100 {
        if iii.is_observed(events) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let ask = async |function_id: &str, payload: Value| {
        let request = CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(10_000),
        };
        provider.call(request).await.unwrap()
    };
    for question in ["allow", "deny", "older"] {
        let answer = json!({
            "session_id": "s", "question_id": question, "dismissed": false, "by": { "channel": "chat" },
            "answers": [{ "header": "Permission", "choice": "Allow once" }],
        });
        assert_eq!(
            ask("harness::ask::answer", answer).await["state"],
            "answered"
        );
    }
    let left = json!({
        "session_id": "s", "question_id": "left", "dismissed": false, "by": { "channel": "chat" },
        "answers": [{ "header": "Permission", "skipped": true }],
    });
    assert_eq!(ask("harness::ask::answer", left).await["state"], "answered");
    // In the agent's terminal: the worker could tell the denial, and only that the other one closed.
    for (question, detail) in [("terminal", "denied"), ("closed", "closed_in_terminal")] {
        let withdraw = json!({
            "session_id": "s", "question_id": question,
            "reason": "answered_in_terminal", "detail": detail,
        });
        ask("harness::ask::withdraw", withdraw).await;
    }
    let answers = || {
        let told = told.lock().unwrap();
        let mut answers: Vec<(String, String)> = told
            .iter()
            .filter(|event| {
                ["attention_approved", "attention_denied"]
                    .iter()
                    .any(|op| event["op"] == *op)
            })
            .map(|event| {
                assert!(!event.to_string().contains("SECRET"), "{event}");
                let text = |key: &str| event[key].as_str().unwrap().to_owned();
                (text("attention_id"), text("op"))
            })
            .collect();
        answers.sort();
        answers
    };
    for _ in 0..100 {
        if answers().len() == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let item = |question: &str| format!("default:harness:attention:ask:s:{question}");
    // Each of them, whatever it decided, is told as answered by a person before its item closes (D-141).
    // One left to the agent is told as that too, and first: an older control plane reads the other alone.
    for question in ["allow", "deny", "older", "left", "terminal", "closed"] {
        let told = told.lock().unwrap();
        let mut of: Vec<&Value> = told
            .iter()
            .filter(|event| event["attention_id"] == item(question))
            .collect();
        // Two sent together may land in either order: `seq` is the one they were told in.
        of.sort_by_key(|event| event["seq"].as_u64().expect("a seq"));
        let ops: Vec<&str> = of
            .iter()
            .filter_map(|event| event["op"].as_str())
            .filter(|op| ["attention_left", "attention_answered", "attention_clear"].contains(op))
            .collect();
        let first: &[&str] = match question {
            "left" => &["attention_left", "attention_answered"],
            _ => &["attention_answered"],
        };
        assert!(ops.starts_with(first), "{question}: {ops:?}");
        assert_eq!(ops.contains(&"attention_left"), question == "left");
    }
    assert_eq!(
        answers(),
        [
            (item("allow"), "attention_approved".to_owned()),
            (item("deny"), "attention_denied".to_owned()),
            (item("terminal"), "attention_denied".to_owned()),
        ]
    );

    provider.shutdown_async().await;
    iii.shutdown_async().await;
}
