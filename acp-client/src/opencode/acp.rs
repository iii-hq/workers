//! The worker end of an in-process ACP adapter.
use crate::rpc::{Inbound, MAX_FRAME_BYTES, RpcClient};
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, DuplexStream, WriteHalf};
use tokio::sync::mpsc::UnboundedReceiver;

pub(super) fn connect<F: Future<Output = ()> + Send + 'static>(
    run: impl FnOnce(DuplexStream) -> F,
) -> (RpcClient, UnboundedReceiver<Inbound>) {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    tokio::spawn(run(theirs));
    let (reader, writer) = tokio::io::split(ours);
    RpcClient::start(reader, writer, MAX_FRAME_BYTES)
}

pub(super) struct Out(pub(super) WriteHalf<DuplexStream>);
impl Out {
    pub(super) async fn send(&mut self, frame: Value) {
        // The worker's end is gone: the loop ends with its next line.
        let _ = self.0.write_all(format!("{frame}\n").as_bytes()).await;
    }

    pub(super) async fn update(&mut self, thread: &str, update: Value) {
        let params = json!({"sessionId": thread, "update": update});
        self.send(json!({"jsonrpc": "2.0", "method": "session/update", "params": params}))
            .await;
    }

    pub(super) async fn reply(&mut self, id: Value, answer: Result<Value, Refusal>) {
        self.send(match answer {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(refusal) => {
                let error = json!({"code": refusal.code, "message": refusal.message});
                json!({"jsonrpc": "2.0", "id": id, "error": error})
            }
        })
        .await;
    }
}
pub(super) const INTERNAL: i64 = -32603;
pub(super) const INVALID: i64 = -32602;
pub(super) const NO_METHOD: i64 = -32601;
pub(super) const SIGN_IN: i64 = -32000;
/// ACP's "Quota exceeded": the account's limit is used up.
pub(super) const LIMIT: i64 = -32003;

/// A request of the worker's that failed.
#[derive(Debug)]
pub(super) struct Refusal {
    pub(super) code: i64,
    pub(super) message: String,
}

pub(super) fn refusal(code: i64, message: impl Into<String>) -> Refusal {
    Refusal {
        code,
        message: message.into(),
    }
}

pub(super) fn too_much() -> Refusal {
    refusal(
        INTERNAL,
        "OpenCode sent too much at once. Send another message to resume.",
    )
}
