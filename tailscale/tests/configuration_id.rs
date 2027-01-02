//! Failures injected between the worker's configuration calls.

#[path = "support/isolated.rs"]
mod isolated;
#[path = "support/seed.rs"]
mod seed;

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use isolated::{Project, listener};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::{accept_async, tungstenite::Message};

enum Failure {
    MissingService,
    ConcurrentDelete,
}

#[tokio::test]
async fn a_missing_service_is_a_failure() {
    let log = boot(Failure::MissingService).await;
    assert!(log.contains("function_not_found"), "{log}");
}

#[tokio::test]
async fn a_concurrent_delete_cannot_install_defaults_or_start_the_worker() {
    let log = boot(Failure::ConcurrentDelete).await;
    assert!(log.contains("no stored tailscale settings"), "{log}");
}

async fn boot(failure: Failure) -> String {
    let socket = listener();
    let project = Project::new(socket.local_addr().unwrap().port());
    socket.set_nonblocking(true).unwrap();
    let listener = TcpListener::from_std(socket).unwrap();
    let worker = project.start_seed(Some("default_https_port: pasted-secret"));
    timeout(Duration::from_secs(20), respond(listener, failure))
        .await
        .expect("worker disconnects");
    worker.expect_failure().await;
    let log = project.worker_log();
    assert!(log.contains("default_https_port"), "{log}");
    log
}

async fn respond(listener: TcpListener, failure: Failure) {
    let (stream, _) = listener.accept().await.unwrap();
    let mut socket = accept_async(stream).await.unwrap();
    let hello = json!({
        "type": "workerregistered",
        "worker_id": "stand-in",
        "features": ["observe.v1", "observe.v2"],
    });
    socket.send(Message::text(hello.to_string())).await.unwrap();
    let mut calls = 0;
    while let Some(Ok(frame)) = socket.next().await {
        let Message::Text(text) = frame else {
            continue;
        };
        let frame: Value = serde_json::from_str(&text).unwrap();
        match frame["type"].as_str() {
            Some("registerfunction") => {
                assert!(!frame["id"].as_str().unwrap().starts_with("tailscale::"));
                continue;
            }
            Some("invokefunction") if frame["invocation_id"].is_string() => {}
            _ => continue,
        }
        let mut reply = json!({
            "type": "invocationresult",
            "invocation_id": frame["invocation_id"],
            "function_id": frame["function_id"],
            "result": {},
        });
        let function = frame["function_id"].as_str().unwrap();
        if function.starts_with("configuration::") {
            calls += 1;
            let data = &frame["data"];
            assert_eq!(data["id"], seed::ENTRY);
            match (calls, function) {
                (1, "configuration::get") => {
                    assert_eq!(data["raw"], true);
                    match failure {
                        Failure::MissingService => {
                            reply.as_object_mut().unwrap().remove("result");
                            reply["error"] = json!({
                                "code": "function_not_found",
                                "message": "no service",
                            });
                        }
                        Failure::ConcurrentDelete => {
                            reply["result"] = json!({ "value": { "node_guard": {} } });
                        }
                    }
                }
                (2, "configuration::ensure") => {
                    assert!(data.get("initial_value").is_none());
                    reply["result"] = json!({
                        "action": "registered",
                        "entry": { "id": seed::ENTRY, "value": null },
                    });
                }
                (3, "configuration::get") => {
                    assert_ne!(data["raw"], true);
                    reply["result"] = json!({ "value": null });
                }
                _ => panic!("unexpected call {calls}: {function}"),
            }
        }
        socket.send(Message::text(reply.to_string())).await.unwrap();
    }
    match failure {
        Failure::MissingService => assert_eq!(calls, 1),
        Failure::ConcurrentDelete => assert_eq!(calls, 3),
    }
}
