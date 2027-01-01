//! The stand-in engine over the SDK's WebSocket, for a test that runs the worker binary: it
//! welcomes each connection, takes every registration, and answers every call from [`answer`].

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

use super::{Shared, answer};

/// Listens on a loopback port and serves connections until the runtime stops; returns the
/// address a worker is given (`--url`).
pub async fn serve(shared: Shared) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(connection(stream, shared.clone()));
        }
    });
    format!("ws://127.0.0.1:{port}")
}

async fn connection(stream: tokio::net::TcpStream, shared: Shared) {
    let Ok(socket) = tokio_tungstenite::accept_async(stream).await else {
        return;
    };
    let (mut tx, mut rx) = socket.split();
    let welcome = json!({ "type": "workerregistered", "worker_id": "stand-in-worker" });
    if tx.send(Message::text(welcome.to_string())).await.is_err() {
        return;
    }
    while let Some(Ok(frame)) = rx.next().await {
        let text = match frame {
            Message::Text(text) => text.to_string(),
            Message::Binary(bytes) => String::from_utf8_lossy(&bytes).to_string(),
            Message::Close(_) => return,
            _ => continue,
        };
        let Ok(message) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let reply = match message["type"].as_str() {
            Some("ping") => json!({ "type": "pong" }),
            Some("invokefunction") => {
                // A call without an id wants no answer.
                let Some(id) = message["invocation_id"].as_str() else {
                    continue;
                };
                let function_id = message["function_id"].as_str().unwrap_or_default();
                let mut reply = json!({
                    "type": "invocationresult",
                    "invocation_id": id,
                    "function_id": function_id,
                });
                match answer(&shared, function_id, message["data"].clone()) {
                    Ok(result) => reply["result"] = result,
                    Err(error) => reply["error"] = error_body(&error),
                }
                reply
            }
            _ => continue,
        };
        if tx.send(Message::text(reply.to_string())).await.is_err() {
            return;
        }
    }
}

/// `remote error (CODE): message`, as [`answer`] words a refusal, back into the SDK's error body.
fn error_body(error: &str) -> Value {
    let parsed = error
        .strip_prefix("remote error (")
        .and_then(|rest| rest.split_once("): "));
    match parsed {
        Some((code, message)) => json!({ "code": code, "message": message }),
        None => json!({ "code": "ERROR", "message": error }),
    }
}
