//! The worker on the bus, against a fake engine: its registrations and
//! their flags, registrations kept in the private state scopes (claimed at
//! the first miss), and a send that defines the delivery queue and enqueues
//! one delivery per device, with no credential in the message.

mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use iii_sdk::{InitOptions, register_worker};
use push_client::bus::{BusEvents, BusQueue};
use push_client::config::PushClientConfig;
use push_client::functions;
use push_client::relay::HttpRelay;
use push_client::service::{PushClient, system_clock};
use push_client::store::{BusKv, Store};
use serde_json::{Value, json};
use support::fake_engine::{FakeEngine, error_of, result_of};

const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

#[derive(Default)]
struct FakeState {
    claimed: bool,
    values: HashMap<(String, String), Value>,
}

const SCOPES: [&str; 3] = ["push-client", "push-client-posted", "push-client-delayed"];

/// The engine's side: the state worker's claim and private accessors, and
/// the queue worker.
fn answer(state: &Arc<Mutex<FakeState>>, frame: &Value) -> Vec<Value> {
    if frame["type"] != "invokefunction" || frame["invocation_id"].is_null() {
        return vec![];
    }
    let data = &frame["data"];
    let mut state = state.lock().unwrap();
    let function = frame["function_id"].as_str().unwrap_or_default();
    let private = function.starts_with("push-client::state::");
    if private && !state.claimed {
        return vec![error_of(frame, "function_not_found", "function not found")];
    }
    let scope = data["scope"].as_str().unwrap_or_default().to_string();
    if private {
        assert!(SCOPES.contains(&scope.as_str()), "only the claimed scopes");
    }
    let key = (
        scope.clone(),
        data["key"].as_str().unwrap_or_default().to_string(),
    );
    let result = match function {
        "state::claim-namespace" => {
            assert_eq!(data["functions_prefix"], "push-client");
            assert_eq!(data["scopes"], json!(SCOPES));
            state.claimed = true;
            json!({"claimed": true, "scopes": SCOPES, "functions": []})
        }
        "push-client::state::get" => state.values.get(&key).cloned().unwrap_or(Value::Null),
        "push-client::state::list" => json!(
            state
                .values
                .iter()
                .filter(|((s, _), _)| *s == scope)
                .map(|(_, v)| v.clone())
                .collect::<Vec<_>>()
        ),
        "push-client::state::compare-and-set" => {
            let current = state.values.get(&key).cloned().filter(|v| !v.is_null());
            if data.get("expected").cloned() == current {
                state.values.insert(key, data["value"].clone());
                json!({"swapped": true, "durable": false})
            } else {
                json!({"swapped": false, "current": current, "durable": false})
            }
        }
        "queue::define" => json!({"queue": data["queue"], "changed": true}),
        "push-client::deliver" if frame["action"]["type"] == "enqueue" => {
            json!({"messageReceiptId": "m1"})
        }
        _ => return vec![],
    };
    vec![result_of(frame, result)]
}

async fn start() -> (FakeEngine, Arc<Mutex<FakeState>>) {
    let state = Arc::new(Mutex::new(FakeState::default()));
    let engine = FakeEngine::start({
        let state = state.clone();
        move |frame| answer(&state, frame)
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let event = functions::register_event(&iii);
    let client = Arc::new(PushClient::new(
        PushClientConfig::default(),
        Store::new(Arc::new(BusKv::new(iii.clone()))),
        Arc::new(HttpRelay::new().unwrap()),
        Arc::new(BusQueue::new(iii.clone())),
        Arc::new(BusEvents {
            iii: iii.clone(),
            function: event,
        }),
        system_clock(),
    ));
    functions::register(&iii, client);
    // The client lives as long as the engine's connection.
    std::mem::forget(iii);
    (engine, state)
}

fn registration() -> Value {
    json!({
        "device_id": "dev-1",
        "label": "Demo phone",
        "platform": "android",
        "relay_url": "https://push.iii.dev",
        "handle": format!("h1_{}", "a".repeat(26)),
        "sender_id": format!("s1_{}", "b".repeat(16)),
        "sender_secret": format!("ss1_{}", "c".repeat(52)),
        "kid": "k1_testvector01",
        "key": KEY,
    })
}

// Prevents: a credential-carrying function others can observe, a forged
// device-changed event, or the queue target listed as a public function.
#[tokio::test]
async fn functions_register_with_their_flags() {
    let (engine, _) = start().await;
    for (id, observable, private) in [
        ("push-client::devices::register", false, false),
        ("push-client::devices::list", true, false),
        ("push-client::devices::remove", true, false),
        // Prevents: the plaintext of every notification shown to observers
        // (review item 8).
        ("push-client::send", false, false),
        ("push-client::test", false, false),
        ("push-client::stats", true, false),
        ("push-client::deliver", true, false),
        ("push-client::on-device-changed", true, true),
    ] {
        let frame = engine.registered(id).await;
        assert_eq!(
            frame.get("observable").is_none(),
            observable,
            "{id} observable"
        );
        assert_eq!(frame["private"] == true, private, "{id} private");
        assert!(
            frame["description"].as_str().is_some_and(|d| !d.is_empty()),
            "{id}"
        );
        assert_eq!(
            frame["request_format"]["additionalProperties"], false,
            "{id}: a closed request"
        );
    }
    let deliver = engine.registered("push-client::deliver").await;
    assert_eq!(deliver["metadata"]["internal"], true);
}

// Prevents: registrations in a public state scope (state::on-changed would
// carry sender secrets), or a send that leaves a credential in the queue.
#[tokio::test]
async fn registrations_live_in_the_claimed_scope_and_sends_enqueue_ciphertext() {
    let (engine, state) = start().await;
    let reply = engine
        .invoke("push-client::devices::register", registration())
        .await;
    assert!(reply["error"].is_null(), "{reply}");
    assert!(reply["result"]["revision"].as_u64().unwrap() > 0);
    {
        let state = state.lock().unwrap();
        assert!(state.claimed, "claimed at the first miss");
        let stored = &state.values[&("push-client".to_string(), "device:dev-1".to_string())];
        assert_eq!(stored["sender_secret"], format!("ss1_{}", "c".repeat(52)));
    }
    assert!(
        engine
            .seen()
            .iter()
            .filter(|f| f["type"] == "invokefunction")
            .all(|f| !f["function_id"]
                .as_str()
                .unwrap_or_default()
                .starts_with("state::set")),
        "never the public state functions"
    );

    let list = engine.invoke("push-client::devices::list", json!({})).await;
    let shown = list["result"].to_string();
    assert!(!shown.contains("ss1_") && !shown.contains(KEY), "{shown}");
    assert_eq!(list["result"]["devices"][0]["state"], "active");

    let sent = engine
        .invoke(
            "push-client::send",
            json!({"collapse": "ses_root_demo", "kind": "alert", "ttl_s": 3600,
                "payload": {"item": {"id": "ny_demo", "summary": "Run npm test", "count": 1}}}),
        )
        .await;
    assert_eq!(sent["result"], json!({"queued": 1}), "{sent}");
    let define = engine
        .find(|f| f["type"] == "invokefunction" && f["function_id"] == "queue::define")
        .await;
    assert_eq!(define["data"]["queue"], "push-client-deliveries");
    let enqueued = engine
        .find(|f| f["type"] == "invokefunction" && f["function_id"] == "push-client::deliver")
        .await;
    assert_eq!(
        enqueued["action"],
        json!({"type": "enqueue", "queue": "push-client-deliveries"})
    );
    let message = enqueued["data"].to_string();
    for leak in ["ss1_", "h1_", KEY, "Run npm test", "push.iii.dev"] {
        assert!(!message.contains(leak), "{leak} in {message}");
    }
    assert_eq!(
        enqueued["data"]["collapse_id"],
        "b7f96b57f1f9d2d39a9de559cbb46444"
    );

    let removed = engine
        .invoke(
            "push-client::devices::remove",
            json!({"device_id": "dev-1"}),
        )
        .await;
    assert_eq!(removed["result"], json!({"removed": true}));
    let list = engine.invoke("push-client::devices::list", json!({})).await;
    assert_eq!(list["result"]["devices"], json!([]));
}

#[tokio::test]
async fn bad_input_answers_a_code() {
    let (engine, _) = start().await;
    let mut bad = registration();
    bad["relay_url"] = json!("https://evil.example");
    let reply = engine.invoke("push-client::devices::register", bad).await;
    assert_eq!(reply["error"]["code"], "RELAY_NOT_ALLOWED", "{reply}");
    let reply = engine
        .invoke("push-client::test", json!({"device_id": "nobody"}))
        .await;
    assert_eq!(reply["error"]["code"], "DEVICE_UNKNOWN", "{reply}");
    let reply = engine.invoke("push-client::stats", json!({})).await;
    assert_eq!(reply["result"]["sent"], 0, "{reply}");
}
