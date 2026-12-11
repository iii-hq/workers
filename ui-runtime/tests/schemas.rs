//! Every function the worker registers ships a typed request and response schema: the registry shows an untyped one
//! (`serde_json::Value`'s `AnyValue`, or none) as "unknown", and CI's interface check
//! (`.github/scripts/collect_worker_interface.py --assert-typed-schemas`) refuses it. Read here from the worker's
//! `registerfunction` frames, sent to a stand-in engine.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use iii_ui_runtime::events::{self, FENCE_FN, ON_VM_EVENT_FN};
use iii_ui_runtime::functions::{self, CLOSE_FN, GC_FN, OPEN_FN, POST_FN, RENEW_FN};
use iii_ui_runtime::runtime::{EventSink, Runtime, RuntimeConfig};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as Ws;

/// CI's rule: a schema is typed when it has one of these keywords.
const SCHEMA_DEFINING_KEYS: [&str; 9] = [
    "type",
    "properties",
    "$ref",
    "allOf",
    "anyOf",
    "oneOf",
    "enum",
    "items",
    "const",
];

fn typed(schema: &Value) -> bool {
    schema
        .as_object()
        .is_some_and(|o| SCHEMA_DEFINING_KEYS.iter().any(|k| o.contains_key(*k)))
}

struct Nowhere;

impl EventSink for Nowhere {
    fn emit(&self, _event: Value) {}
}

/// A stand-in engine: accepts one worker, tells it the engine's features, and passes on every `registerfunction`.
async fn engine(listener: tokio::net::TcpListener, registered: mpsc::UnboundedSender<Value>) {
    let (tcp, _) = listener.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
    let hello = json!({
        "type": "workerregistered",
        "worker_id": "00000000-0000-0000-0000-000000000001",
        "features": ["observe.v1", "observe.v2", "observe.capture", "local-dispatch.v1"],
    });
    ws.send(Ws::text(hello.to_string())).await.unwrap();
    while let Some(Ok(frame)) = ws.next().await {
        let Ws::Text(text) = frame else { continue };
        let msg: Value = serde_json::from_str(text.as_str()).unwrap();
        if msg["type"] == "registerfunction" {
            let _ = registered.send(msg);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_function_has_a_typed_request_and_response() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (tx, mut rx) = mpsc::unbounded_channel();
    tokio::spawn(engine(listener, tx));
    let iii = Arc::new(iii_sdk::register_worker(
        &url,
        iii_sdk::InitOptions::default(),
    ));
    let runtime = Runtime::new(RuntimeConfig::default(), Arc::new(Nowhere));
    events::register(&iii);
    functions::register(&iii, &runtime);

    let wanted = [
        OPEN_FN,
        POST_FN,
        RENEW_FN,
        CLOSE_FN,
        GC_FN,
        ON_VM_EVENT_FN,
        FENCE_FN,
    ];
    let mut seen: BTreeMap<String, Value> = BTreeMap::new();
    let until = Instant::now() + Duration::from_secs(10);
    while !wanted.iter().all(|id| seen.contains_key(*id)) {
        let left = until.saturating_duration_since(Instant::now());
        let msg = tokio::time::timeout(left, rx.recv())
            .await
            .unwrap_or_else(|_| panic!("registered only {:?}", seen.keys()))
            .unwrap();
        seen.insert(msg["id"].as_str().unwrap().to_string(), msg);
    }
    let mut untyped = Vec::new();
    for (id, msg) in &seen {
        for field in ["request_format", "response_format"] {
            if !typed(&msg[field]) {
                untyped.push(format!("{id}.{field}: {}", msg[field]));
            }
        }
    }
    assert!(untyped.is_empty(), "untyped schemas: {untyped:#?}");
    iii.shutdown_async().await;
}
