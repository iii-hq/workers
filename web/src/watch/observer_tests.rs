//! Observers as the SDK makes them, with a stand-in for the engine that
//! announces them.

use std::sync::Arc;
use std::time::Duration;

use chrono::{TimeDelta, Utc};
use futures::{SinkExt, StreamExt};
use iii_sdk::{IIIClient, InitOptions, register_worker};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

use super::super::reading::Reading;
use super::super::types::{Part, StopOn, WatchSpec};
use super::*;
use crate::config::WebConfig;

/// A worker with this module registered and these observers of its event, and
/// the `args_format` it registered the event with.
async fn observed_by(observers: Vec<Value>) -> (Arc<IIIClient>, Value) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (tell, mut args_format) = mpsc::unbounded_channel();
    let count = observers.len();
    tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut worker = accept_async(socket).await.unwrap();
        let greeting = json!({
            "type": "workerregistered",
            "worker_id": "stand-in",
            "features": ["observe.v1", "observe.v2"],
        });
        let greeting = Message::text(greeting.to_string());
        worker.send(greeting).await.unwrap();
        while let Some(Ok(message)) = worker.next().await {
            let Message::Text(text) = message else {
                continue;
            };
            let frame: Value = serde_json::from_str(&text).unwrap();
            if frame["type"] != "registerfunction" || frame["id"] != ON_EVENT_FN {
                continue;
            }
            tell.send(frame["args_format"].clone()).unwrap();
            for (n, observer) in observers.iter().enumerate() {
                let added = json!({
                    "type": "observeradded",
                    "function_id": ON_EVENT_FN,
                    "revision": n + 1,
                    "observer": observer,
                });
                let added = Message::text(added.to_string());
                worker.send(added).await.unwrap();
            }
        }
    });
    let iii = Arc::new(register_worker(&url, InitOptions::default()));
    super::super::register(&iii, &WebConfig::default().into_shared());
    let ready = async {
        let format = args_format.recv().await.unwrap();
        while iii.observers(ON_EVENT_FN).len() < count {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        format
    };
    let format = tokio::time::timeout(Duration::from_secs(10), ready)
        .await
        .expect("the observers are active");
    (iii, format)
}

fn watch(id: &str) -> Watch {
    let now = Utc::now();
    let spec = WatchSpec {
        watch_id: id.into(),
        part: Part {
            url: "https://site.test/".into(),
            selector: None,
            ignore: Vec::new(),
            text_appears: None,
            text_disappears: None,
        },
        every_minutes: 15,
        stop_on: StopOn::Gone,
        expires_at: now + TimeDelta::days(1),
    };
    let reading = Reading {
        lines: vec!["x".into()],
        characters: 1,
        beginning: "x".into(),
    };
    Watch::start(spec, reading, 0, now)
}

#[tokio::test]
async fn an_observer_hears_of_the_watch_in_its_args_or_filters() {
    use Audience::{Nobody, Others, Own};
    let one = json!({ "$eq": "w1" });
    let kind = |kind: &str| json!({ "$any": { "@.kind": { "$eq": kind } } });
    for (args, filters, of_w1, of_w2) in [
        (json!({ "watch_id": "w1" }), json!({}), Own, Nobody),
        // Narrowed, it still observes the watch.
        (
            json!({ "watch_id": "w1" }),
            json!({ "input.items": { "$any": {
                "@.kind": { "$eq": "changed" }, "@.added.more": { "$gte": 5 },
            } } }),
            Own,
            Nobody,
        ),
        (json!({}), json!({ "input.watch_id": one }), Own, Nobody),
        (
            json!({}),
            json!({ "input.watch_id": one, "input.items": kind("page_gone") }),
            Own,
            Nobody,
        ),
        (
            json!({}),
            json!({ "input.watch_id": one, "input.final_event": { "$eq": true } }),
            Own,
            Nobody,
        ),
        (
            json!({}),
            json!({ "input.watch_id": one, "input.stopped_because": { "$eq": "expired" } }),
            Own,
            Nobody,
        ),
        (json!({}), json!({}), Others, Others),
        (
            json!({}),
            json!({ "input.items": kind("text_appeared") }),
            Others,
            Others,
        ),
        // No event has a kind of its own: an observer of one hears nothing.
        (
            json!({}),
            json!({ "input.kind": { "$eq": "changed" } }),
            Nobody,
            Nobody,
        ),
        (
            json!({}),
            json!({ "input.watch_id": { "$ne": "w2" } }),
            Others,
            Nobody,
        ),
        // It takes every watch there is, so it names none.
        (
            json!({}),
            json!({ "input.watch_id": { "$ne": "" } }),
            Others,
            Others,
        ),
    ] {
        let what = format!("{args} {filters}");
        let observer = json!({
            "id": "o1", "target": "chat::told", "args": args, "filters": filters,
        });
        let (iii, _) = observed_by(vec![observer]).await;
        let observers = iii.observers(ON_EVENT_FN);
        assert_eq!(audience(&observers, &watch("w1")), of_w1, "{what}");
        assert_eq!(audience(&observers, &watch("w2")), of_w2, "{what}");
        iii.shutdown_async().await;
    }
}

#[tokio::test]
async fn the_event_takes_a_watch_id_and_reaches_only_who_named_it() {
    let observer = json!({
        "id": "o1", "target": "chat::told", "args": { "watch_id": "w1" }, "filters": {},
    });
    let (iii, args_format) = observed_by(vec![observer]).await;
    assert!(args_format["properties"]["watch_id"].is_object());
    assert_eq!(args_format["additionalProperties"], json!(false));
    assert!(args_format["required"].is_null(), "filters are enough");
    // What the SDK itself asks before it delivers a call.
    let reaches = |id: &str| {
        let call = example(&watch(id), id, &[ChangeKind::Changed], None);
        iii.is_observed_for(ON_EVENT_FN, &call)
    };
    assert!(reaches("w1"));
    assert!(!reaches("w2"), "another chat's watch");
    iii.shutdown_async().await;
}
