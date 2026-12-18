// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The engine adds `_caller_worker_id` to the input of every call a worker
//! makes, so Compose's calls of `worker::*` carry it. Every handler decodes
//! its input as `Payload<T>`; the strict requests must take the stamp and
//! still refuse any other unknown field.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures::{SinkExt, StreamExt};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::errors::{ENGINE_CALLER_FIELD, Payload, SandboxError};
use super::{InitOptions, SandboxConfig, SandboxRegistry, register_all};
use crate::wire::*;

const WIRE_EXAMPLES: &str = include_str!("../../tests/fixtures/wire_examples.json");
const WORKER_SEAL: &str = include_str!("../../tests/fixtures/worker_seal.json");

fn fixture(source: &str, name: &str) -> Value {
    let all: Value = serde_json::from_str(source).unwrap();
    all.get(name)
        .cloned()
        .unwrap_or_else(|| panic!("no {name}"))
}

fn with(mut body: Value, field: &str) -> Value {
    body.as_object_mut()
        .unwrap()
        .insert(field.into(), json!("6f1c2a5e-6d1b-4c1e-9a5f-2b1d7f0e9c3a"));
    body
}

/// The request, written back, or the error payload a handler answers for
/// `body`, decoded the way the SDK hands it to the handler.
fn decode<T: DeserializeOwned + Serialize>(body: Value) -> Result<Value, Value> {
    serde_json::from_value::<Payload<T>>(body)
        .expect("any JSON reaches the handler")
        .decode()
        .map(|req| serde_json::to_value(req).unwrap())
        .map_err(|e| e.0.to_payload())
}

type Decode = fn(Value) -> Result<Value, Value>;

/// Each `worker::*` operation and `adapter::info`, with the contract's example.
fn worker_requests() -> Vec<(&'static str, Value, Decode)> {
    let ex = |name| fixture(WIRE_EXAMPLES, name);
    vec![
        (
            WORKER_START_SEALED,
            fixture(WORKER_SEAL, "start"),
            decode::<WorkerStartSealedRequest>,
        ),
        (
            WORKER_SEAL_EVENTS,
            fixture(WORKER_SEAL, "events_request"),
            decode::<WorkerSealEventsRequest>,
        ),
        (
            WORKER_STATUS,
            ex("WorkerStatusRequest"),
            decode::<WorkerStatusRequest>,
        ),
        (
            WORKER_STOP,
            ex("WorkerStopRequest"),
            decode::<WorkerStopRequest>,
        ),
        (
            WORKER_START,
            ex("WorkerStartRequest"),
            decode::<WorkerStartRequest>,
        ),
        (
            WORKER_PREPARE,
            ex("WorkerPrepareRequest"),
            decode::<WorkerPrepareRequest>,
        ),
        (
            WORKER_BUILD,
            ex("WorkerBuildRequest"),
            decode::<WorkerBuildRequest>,
        ),
        (
            WORKER_LOGS,
            ex("WorkerLogsRequest"),
            decode::<WorkerLogsRequest>,
        ),
        (
            WORKER_DESTROY,
            ex("WorkerDestroyRequest"),
            decode::<WorkerDestroyRequest>,
        ),
        (
            "adapter::info",
            ex("AdapterInfoRequest"),
            decode::<AdapterInfoRequest>,
        ),
    ]
}

/// Whether the request refuses an unknown field, probed on its example.
fn strict(decode: Decode, body: &Value) -> bool {
    decode(with(body.clone(), "_other")).is_err()
}

fn assert_s001_unknown(answer: Result<Value, Value>, field: &str, what: &str) {
    let payload = answer.expect_err(what);
    assert_eq!(payload["code"], "S001", "{what}: {payload}");
    let message = payload["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("unknown field `{field}`")),
        "{what}: {message}"
    );
}

#[test]
fn every_worker_request_decodes_with_the_engine_caller_stamp() {
    for (op, body, decode) in worker_requests() {
        let plain = decode(body.clone());
        assert!(plain.is_ok(), "{op}: {plain:?}");
        let stamped = decode(with(body, ENGINE_CALLER_FIELD));
        assert_eq!(stamped, plain, "{op}: the stamp is dropped, nothing else");
    }
}

#[test]
fn strict_requests_still_refuse_any_other_unknown_field() {
    let requests = worker_requests();
    let strict_ops: Vec<_> = requests
        .iter()
        .filter(|(_, body, decode)| strict(*decode, body))
        .map(|(op, ..)| *op)
        .collect();
    for op in [WORKER_START_SEALED, WORKER_SEAL_EVENTS] {
        assert!(strict_ops.contains(&op), "{op} is strict");
    }
    for (op, body, decode) in requests {
        if !strict_ops.contains(&op) {
            continue;
        }
        assert_s001_unknown(decode(with(body.clone(), "_other")), "_other", op);
        let both = with(with(body.clone(), ENGINE_CALLER_FIELD), "_other");
        assert_s001_unknown(decode(both), "_other", op);
        // The engine stamps the top level only: below it, the stamp is a
        // field like any other, refused where the inner type is strict.
        let inner = body
            .as_object()
            .unwrap()
            .iter()
            .filter(|(_, v)| v.is_object());
        for (key, value) in inner {
            let mut nested = body.clone();
            nested[key] = with(value.clone(), "_other");
            if decode(nested.clone()).is_ok() {
                continue;
            }
            nested[key] = with(value.clone(), ENGINE_CALLER_FIELD);
            assert_s001_unknown(decode(nested), ENGINE_CALLER_FIELD, op);
        }
    }
}

/// Through the SDK's dispatch, as Compose's calls arrive: a stamped call
/// reaches the handler (its wrong token is the refusal), an `_other` field
/// is still S001.
#[tokio::test]
async fn sealed_calls_through_the_engine_reach_the_handler() {
    // The SDK marks a connected worker in `~/.iii/run`, and the handlers
    // make `~/.iii/sandbox/workers`: never the runner's.
    let _home = crate::cli::test_support::TempHome::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let iii = iii_sdk::register_worker(
        &format!("ws://{}", listener.local_addr().unwrap()),
        InitOptions::default(),
    );
    register_all(
        &iii,
        Arc::new(SandboxConfig::default()),
        Arc::new(SandboxRegistry::default()),
    );
    let (stream, _) = listener.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
    let registered = r#"{"type":"workerregistered","worker_id":"t"}"#;
    ws.send(Message::Text(registered.into())).await.unwrap();

    let refused = SandboxError::Unauthorized.code().as_str();
    let mut calls = BTreeMap::new();
    // The sealed operations and the two Compose calls on a sealed run.
    let ops = [
        WORKER_START_SEALED,
        WORKER_SEAL_EVENTS,
        WORKER_STATUS,
        WORKER_STOP,
    ];
    for (op, mut body, decode) in worker_requests() {
        if !ops.contains(&op) {
            continue;
        }
        body["auth"] = json!("not-the-token");
        calls.insert(
            uuid::Uuid::new_v4(),
            (op, with(body.clone(), ENGINE_CALLER_FIELD), refused),
        );
        if strict(decode, &body) {
            calls.insert(uuid::Uuid::new_v4(), (op, with(body, "_other"), "S001"));
        }
    }
    assert_eq!(
        calls.len(),
        ops.len() + 2,
        "both sealed requests are strict"
    );
    for (id, (op, data, _)) in &calls {
        let frame = json!({
            "type": "invokefunction",
            "invocation_id": id,
            "function_id": format!("sandbox-libkrun::{op}"),
            "data": data,
        });
        ws.send(Message::Text(frame.to_string().into()))
            .await
            .unwrap();
    }

    let mut answers = BTreeMap::new();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while answers.len() < calls.len() {
            let Message::Text(text) = ws.next().await.unwrap().unwrap() else {
                continue;
            };
            let frame: Value = serde_json::from_str(&text).unwrap();
            if frame["type"] == "invocationresult" {
                let id: uuid::Uuid =
                    serde_json::from_value(frame["invocation_id"].clone()).unwrap();
                answers.insert(id, frame);
            }
        }
    })
    .await
    .expect("every call is answered");

    for (id, (op, data, code)) in &calls {
        let error = &answers[id]["error"];
        let message = error["message"].as_str().unwrap_or_default();
        let payload: Value = message
            .find('{')
            .and_then(|at| serde_json::from_str(&message[at..]).ok())
            .unwrap_or_else(|| panic!("{op}: {}", answers[id]));
        assert_eq!(payload["code"], *code, "{op} {data}: {payload}");
        // The wire shape the contract names, and no backtrace of the adapter.
        assert_eq!(error["code"], "invocation_failed", "{op}: {error}");
        assert!(message.starts_with("handler error: {"), "{op}: {message}");
        assert!(error.get("stacktrace").is_none(), "{op}: {error}");
    }
}
