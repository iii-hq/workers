//! Who gets what while a person has control, asked of the registered functions:
//! a refusal that one of them lost shows here, whatever its helper's test says.
//! No emulator is needed, since the refusal comes before anything else.

use std::sync::Arc;
use std::time::Duration;

use android::config::WorkerConfig;
use android::emulators::Emulators;
use android::events::Events;
use android::functions::{catalog, register_all};
use iii_device_control::Chats;
use iii_sdk::{IIIClient, InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::mpsc;

#[path = "support/engine.rs"]
mod support;
use support::engine;

const UDID: &str = "Pixel_7";

/// Every argument any of the functions needs.
fn input(holder: Option<&str>) -> Value {
    let mut input = json!({
        "udid": UDID, "kind": "tap", "phase": "down", "x": 1, "y": 1, "button": "home",
        "text": "x", "keys": ["enter"], "bundle_id": "com.example.app",
        "url": "https://example.com", "seconds": 30, "ref": "e1",
    });
    if let Some(holder) = holder {
        input["holder"] = json!(holder);
    }
    input
}

/// Call `id` and return the error it ends with, or nothing.
async fn call(
    wire: &mpsc::UnboundedSender<Value>,
    captured: &mut mpsc::UnboundedReceiver<Value>,
    id: &str,
    n: u32,
    who: &Value,
    data: Value,
) -> String {
    let invocation = format!("00000000-0000-4000-8000-{n:012}");
    let mut message = json!({
        "type": "invokefunction", "invocation_id": invocation, "function_id": id, "data": data,
    });
    let message_fields = message.as_object_mut().unwrap();
    message_fields.extend(who.as_object().unwrap().clone());
    wire.send(message).unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let frame = captured.recv().await.unwrap();
            if frame["type"] == "invocationresult" && frame["invocation_id"] == invocation {
                break match &frame["error"] {
                    Value::Null => String::new(),
                    error => error.to_string(),
                };
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{id} did not answer"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn while_a_person_has_control_every_function_keeps_the_others_out() {
    let (address, wire, mut captured) = engine().await;
    let iii: Arc<IIIClient> = Arc::new(register_worker(&address, InitOptions::default()));
    let events = Events::register(&iii);
    let emulators = Emulators::new(
        WorkerConfig::default().into_shared(),
        None,
        events,
        Chats::new(iii.clone()),
    );
    register_all(&iii, &emulators);
    // They come in no fixed order.
    let mut coming: Vec<&str> = catalog().iter().map(|function| function.id).collect();
    let mut private_video = false;
    while !coming.is_empty() {
        let registered = tokio::time::timeout(Duration::from_secs(20), captured.recv())
            .await
            .unwrap_or_else(|_| panic!("never registered: {coming:?}"))
            .unwrap();
        if registered["id"] == "android::video" {
            private_video = registered["observable"] == false;
        }
        coming.retain(|id| registered["id"] != *id);
    }
    assert!(private_video);
    let chat = json!({ "baggage": "iii.session.id=s-agent" });
    let why = call(
        &wire,
        &mut captured,
        "android::video",
        900,
        &chat,
        input(None),
    )
    .await;
    assert!(why.contains("not for a chat"), "{why}");
    assert!(
        emulators
            .controls
            .ask(&format!("default/{UDID}"), "window", 60, false)
            .changed
    );

    let script = json!({});
    let turn = json!({ "baggage": "iii.session.id=s-agent" });
    let observer = json!({ "metadata": { "__harness_session": "s-agent" } });
    let open_to_all = [
        "android::tenants::list",
        "android::devices::list",
        "android::storage",
        "android::media::list",
        "android::media::read",
        "android::media::delete",
        "android::media::delete-left-over",
        // Another person may watch.
        "android::watch",
    ];
    let mut n = 0;
    for spec in catalog() {
        if open_to_all.contains(&spec.id) {
            continue;
        }
        // The word is worth nothing from a chat.
        for (who, chat) in [(&script, false), (&turn, true), (&observer, true)] {
            for holder in [None, Some("window")] {
                let person_may = !chat
                    && (holder.is_some()
                        || matches!(spec.id, "android::frame" | "android::control"));
                if person_may {
                    continue;
                }
                let mut data = input(holder);
                if spec.id == "android::control" {
                    data["holder"] = json!("window");
                }
                n += 1;
                let error = call(&wire, &mut captured, spec.id, n, who, data).await;
                let wanted = match spec.id {
                    "android::control" => "not for a chat",
                    _ => "a person has control",
                };
                assert!(
                    error.contains(wanted),
                    "{} by {who} with {holder:?}: {error}",
                    spec.id
                );
            }
        }
    }
    assert!(n > 60, "{n}");
    iii.shutdown_async().await;
}
