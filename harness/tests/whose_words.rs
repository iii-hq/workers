//! Whose words a turn goes by, against a real iii 0.28 engine: what tells the
//! person from an agent or another worker is the name of the calling
//! connection, which the engine stamps, and for what the control plane hands
//! over, whoever it says asked. A call of the turn's agent then says it
//! (`__harness_turn`), and "Deploy the fix" goes by that.
//!
//! Skipped without an iii 0.28+ engine binary, as `ask_relay_engine.rs`.

#[path = "support/engine.rs"]
mod engine;

use engine::{isolated_engine_028, worker_options};

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use harness::config::{DefaultModel, WorkerConfig};
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

type Store = Arc<Mutex<BTreeMap<(String, String), Value>>>;

fn scope_key(data: &Value) -> (String, String) {
    (
        data["scope"].as_str().unwrap_or_default().to_owned(),
        data["key"].as_str().unwrap_or_default().to_owned(),
    )
}

/// State over one map, and the sessions: each of them exists.
async fn backends(url: &str, store: &Store) -> IIIClient {
    let stub = register_worker(url, worker_options("words-test-backends"));
    let register = |id: &str, answer: fn(&Store, &Value) -> Value| {
        let store = store.clone();
        stub.register_function(
            id,
            RegisterFunction::new(move |data: Value| {
                Ok::<_, iii_sdk::Error>(answer(&store, &data))
            }),
        );
    };
    for id in ["harness::state::get", "state::get"] {
        register(id, |store, data| {
            let value = store.lock().unwrap().get(&scope_key(data)).cloned();
            value.unwrap_or(Value::Null)
        });
    }
    register("state::set", |store, data| {
        let value = data["value"].clone();
        store.lock().unwrap().insert(scope_key(data), value);
        json!({})
    });
    register("state::delete", |store, data| {
        store.lock().unwrap().remove(&scope_key(data));
        json!({})
    });
    for id in ["harness::state::list", "state::list"] {
        register(id, |store, data| {
            let store = store.lock().unwrap();
            let of_scope = store
                .iter()
                .filter(|((scope, _), _)| data["scope"] == *scope);
            let values: Vec<&Value> = of_scope.map(|(_, value)| value).collect();
            json!({ "values": values })
        });
    }
    register("harness::state::compare-and-set", |store, data| {
        let mut store = store.lock().unwrap();
        let current = store.get(&scope_key(data)).cloned().unwrap_or(Value::Null);
        if data.get("expected").unwrap_or(&Value::Null) != &current {
            return json!({ "swapped": false, "current": current });
        }
        store.insert(scope_key(data), data["value"].clone());
        json!({ "swapped": true })
    });
    register(
        "session::get",
        |_, data| json!({ "meta": { "session_id": data["session_id"], "metadata": {} } }),
    );
    register(
        "session::ensure",
        |_, data| json!({ "meta": { "session_id": data["session_id"], "metadata": {} }, "created": true }),
    );
    register("session::append", |store, data| {
        let session = data["session_id"].as_str().unwrap_or_default().to_owned();
        let mut store = store.lock().unwrap();
        store.insert(("appended".into(), session), data["message"].clone());
        json!({ "entry_id": data["entry_id"] })
    });
    for id in ["session::set-status", "session::patch-meta"] {
        register(id, |_, _| json!({}));
    }
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("backends registered");
    stub
}

/// The harness's functions, as its worker registers them.
async fn harness_on(url: &str) -> Arc<IIIClient> {
    let iii = Arc::new(register_worker(url, worker_options("harness")));
    let cfg = WorkerConfig {
        session_timeout_ms: 5_000,
        dispatch_timeout_ms: 5_000,
        default_model: Some(DefaultModel {
            model: "fake::m".into(),
            thinking_level: None,
        }),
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

fn turn_key(session: &str) -> (String, String) {
    ("harness_turn".into(), session.into())
}

struct Scene {
    url: String,
    store: Store,
}

impl Scene {
    /// A conversation whose turn waits for a function, and a card of its agent.
    fn waits(&self, session: &str, by_person: bool) {
        let turn = json!({
            "turn_id": format!("t-{session}"), "session_id": session, "status": "awaiting_functions",
            "step": 1, "turn_count": 1, "depth": 0, "by_person": by_person,
            "options": { "model": "m", "provider": "fake", "max_turns": 16 },
            "calls": { "c1": { "state": "pending", "function_id": "test::slow" } },
            "created_at": 1, "updated_at": 1
        });
        let card = json!({
            "session_id": session, "question_id": "q", "turn_id": format!("t-{session}"),
            "questions": [{ "header": "Builds", "question": "How?",
                "options": [{ "label": "Isolate" }, { "label": "Allow-list" }] }],
            "about": { "class": "scope" }, "asked_at": 1, "on_expiry": "block", "state": "open"
        });
        // The store compares whole values, as the harness writes them.
        let card: harness::ask_store::Entry = serde_json::from_value(card).unwrap();
        let card = serde_json::to_value(card).unwrap();
        let mut store = self.store.lock().unwrap();
        store.insert(turn_key(session), turn);
        store.insert(("harness_ask".into(), format!("{session}/q")), card);
    }

    fn by_person(&self, session: &str) -> bool {
        let store = self.store.lock().unwrap();
        let turn = store.get(&turn_key(session)).expect("a turn");
        turn["by_person"] == true
    }

    async fn worker(&self, name: &str) -> IIIClient {
        let worker = register_worker(&self.url, worker_options(name));
        worker
            .wait_until_registered(Duration::from_secs(5))
            .await
            .expect("it connects");
        // The engine takes the name in after the connection.
        let known = json!({ "name": name, "namespace": "default" });
        for _ in 0..100 {
            let info = call(&worker, "engine::workers::info", known.clone()).await;
            if info.is_ok_and(|info| info["worker"]["name"] == name) {
                return worker;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the engine does not know {name}");
    }
}

async fn call(by: &IIIClient, function: &str, payload: Value) -> Result<Value, String> {
    let request = CallRequest {
        function_id: function.into(),
        payload,
        action: None,
        timeout_ms: Some(20_000),
    };
    by.call(request).await.map_err(|error| error.to_string())
}

fn send_to(session: &str) -> Value {
    json!({ "session_id": session, "message": "Deploy the fix", "idempotency_key": format!("k-{session}") })
}

fn local(through: &str, session: Option<&str>) -> Value {
    let kind = if session.is_some() { "agent" } else { "user" };
    json!({ "origin": "local", "actor": { "type": kind, "session_id": session },
        "via": { "worker_name": through } })
}

fn cloud() -> Value {
    json!({ "origin": "cloud", "actor": { "type": "cloud_user", "id": "key-1" } })
}

fn channel() -> Value {
    json!({ "origin": "channel", "actor": { "type": "user" }, "via": { "worker_name": "slack" } })
}

// Prevents: a fix put live by what another agent or worker wrote in the
// person's chat, and the person's own words not counting where they type.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_harness_knows_what_the_person_typed_by_who_calls() {
    let Some(engine) = isolated_engine_028().await else {
        eprintln!("skipped: no iii 0.28+ engine binary");
        return;
    };
    let store: Store = Arc::default();
    let _backends = backends(&engine.url, &store).await;
    let harness = harness_on(&engine.url).await;
    let scene = Scene {
        url: engine.url.clone(),
        store,
    };

    // Straight to the harness, in the middle of a turn that somebody else, or the person, began.
    for (n, (name, theirs)) in [
        ("browser:1a2b", true),
        ("ide-ios-1a2b", true),
        ("iii-desktop-1a2b", true),
        ("harness-tui-1a2b", true),
        ("slack", false),
        ("kanban", false),
        ("mail-bridge", false),
    ]
    .into_iter()
    .enumerate()
    {
        let session = format!("s-{n}");
        scene.waits(&session, !theirs);
        let by = scene.worker(name).await;
        call(&by, "harness::send", send_to(&session)).await.unwrap();
        assert_eq!(scene.by_person(&session), theirs, "{name}");
        by.shutdown_async().await;
    }

    // Through the control plane, which says who asked: the harness takes it from no other worker.
    let plane = scene.worker("control-plane").await;
    plane.register_function(
        "control-plane::status",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!({}))),
    );
    plane
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("it is the control plane");
    let other = scene.worker("mail-bridge").await;
    let page = || local("browser:1a2b", None);
    for (n, (asked, theirs)) in [
        (page(), true),
        (cloud(), true),
        (local("browser:1a2b", Some("another")), false),
        (local("mail-bridge", None), false),
    ]
    .into_iter()
    .enumerate()
    {
        let session = format!("p-{n}");
        scene.waits(&session, !theirs);
        let message = json!({
            "external_id": session, "message_id": format!("m-{n}"), "text": "Deploy the fix", "by": asked,
        });
        let forged = call(&other, "harness::activities::message", message.clone()).await;
        assert!(forged.unwrap_err().contains("FORBIDDEN"));
        assert_eq!(scene.by_person(&session), !theirs, "nothing came");
        let sent = call(&plane, "harness::activities::message", message).await;
        assert_eq!(sent.unwrap()["status"], "completed", "{asked}");
        assert_eq!(scene.by_person(&session), theirs, "{asked}");

        // A conversation it starts, whose turn nothing runs here: what it goes by is on the record all the same.
        let started = format!("n-{n}");
        let order = json!({
            "kind": "agent.session", "external_id": started, "input": { "message": "Deploy the fix" },
            "order_id": format!("o-{n}"), "by": asked,
        });
        let _ = call(&plane, "harness::activities::start", order).await;
        assert_eq!(scene.by_person(&started), theirs, "{asked}");
    }

    // The answer to a card: in a client of the person's, or in iii cloud, the turn goes on as it was.
    let person = scene.worker("browser:1a2b").await;
    let straight = |session: &str| {
        json!({ "session_id": session, "question_id": "q", "by": { "channel": "chat" },
            "answers": [{ "header": "Builds", "choice": "Isolate" }] })
    };
    let relayed = |session: &str, by: Value| {
        json!({ "attention_id": format!("default:harness:attention:ask:{session}:q"),
            "external_id": session, "action_id": "answer", "input": "Isolate", "by": by })
    };
    for (n, before) in [true, false].into_iter().enumerate() {
        for (from, by, asked, theirs) in [
            ("a", &person, None, true),
            ("b", &other, None, false),
            ("c", &plane, Some(page()), true),
            ("d", &plane, Some(cloud()), true),
            ("e", &plane, Some(channel()), false),
        ] {
            let session = format!("q-{n}{from}");
            scene.waits(&session, before);
            let answered = match asked {
                None => call(by, "harness::ask::answer", straight(&session)).await,
                Some(who) => {
                    let respond = "harness::activities::respond";
                    call(by, respond, relayed(&session, who)).await
                }
            };
            let answered = answered.unwrap();
            let state = answered["state"].as_str().or(answered["status"].as_str());
            assert!(
                matches!(state, Some("answered" | "completed")),
                "{answered}"
            );
            assert_eq!(scene.by_person(&session), before && theirs, "{session}");
        }
    }

    for worker in [plane, other, person] {
        worker.shutdown_async().await;
    }
    harness.shutdown_async().await;
}

// Prevents: several questions of one card that only the conversation itself can answer (D-280), and half of an
// answer that goes on without the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn several_questions_of_a_card_are_answered_together_through_the_control_plane() {
    let Some(engine) = isolated_engine_028().await else {
        eprintln!("skipped: no iii 0.28+ engine binary");
        return;
    };
    let store: Store = Arc::default();
    let _backends = backends(&engine.url, &store).await;
    let harness = harness_on(&engine.url).await;
    let scene = Scene {
        url: engine.url.clone(),
        store,
    };
    let plane = scene.worker("control-plane").await;
    plane.register_function(
        "control-plane::status",
        RegisterFunction::new(|_: Value| Ok::<_, iii_sdk::Error>(json!({}))),
    );
    plane
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("it is the control plane");
    let kept = |scope: &str, key: &str| {
        let key = (scope.to_owned(), key.to_owned());
        scene.store.lock().unwrap().get(&key).cloned()
    };
    for session in ["s", "left"] {
        scene.waits(session, true);
        let key = format!("{session}/q");
        let mut two = kept("harness_ask", &key).unwrap();
        let another = json!({ "header": "Lock file", "question": "Commit it?", "options": [] });
        two["questions"].as_array_mut().unwrap().push(another);
        let two: harness::ask_store::Entry = serde_json::from_value(two).unwrap();
        let two = serde_json::to_value(two).unwrap();
        let mut store = scene.store.lock().unwrap();
        store.insert(("harness_ask".into(), key), two);
    }
    let card = |session: &str| kept("harness_ask", &format!("{session}/q")).unwrap();

    let respond = async |session: &str, input: Value| {
        let answer = json!({ "attention_id": format!("default:harness:attention:ask:{session}:q"),
            "external_id": session, "action_id": "answer", "input": input, "by": cloud() });
        call(&plane, "harness::activities::respond", answer)
            .await
            .unwrap()
    };
    for (input, reason) in [
        (json!("Isolate"), "invalid_input"),
        (json!({ "answers": ["Isolate"] }), "invalid_input"),
        (json!({ "answers": [null, null, null] }), "invalid_input"),
    ] {
        let refused = respond("s", input).await;
        assert_eq!(refused["status"], "refused", "{refused}");
        assert_eq!(refused["reason"], reason, "{refused}");
        assert_eq!(card("s")["state"], "open", "it still waits");
    }
    let answered = respond("s", json!({ "answers": ["Isolate", null] })).await;
    assert_eq!(answered["status"], "completed", "{answered}");
    let closed = card("s");
    assert_eq!(closed["state"], "answered", "{closed}");
    assert_eq!(
        closed["answer_text"],
        "Builds: Isolate\nLock file: (skipped)"
    );

    // Every one left to the agent (D-293): its turn, which goes on, is handed that each question is its own to decide.
    let answered = respond("left", json!({ "answers": [null, null] })).await;
    assert_eq!(answered["status"], "completed", "{answered}");
    let closed = card("left");
    assert_eq!(
        (&closed["state"], &closed["outcome"]),
        (&json!("answered"), &json!("answered")),
        "{closed}"
    );
    let words = "(skipped) I leave this one to you: go on with your own judgement.";
    let words = format!("Builds: {words}\nLock file: {words}");
    assert_eq!(closed["answer_text"], words);
    let told = kept("appended", "left").expect("the agent is told");
    assert_eq!(told["role"], "user", "{told}");
    assert_eq!(told["content"][0]["text"], words, "{told}");

    plane.shutdown_async().await;
    harness.shutdown_async().await;
}
