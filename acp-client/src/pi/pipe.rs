//! The worker's side of pi's connection.

use crate::rpc::{Inbound, MAX_FRAME_BYTES, RpcClient};
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, DuplexStream, WriteHalf};
use tokio::sync::mpsc::UnboundedReceiver;

pub fn connect<F: std::future::Future<Output = ()> + Send + 'static>(
    run: impl FnOnce(DuplexStream) -> F,
) -> (RpcClient, UnboundedReceiver<Inbound>) {
    let (ours, theirs) = tokio::io::duplex(64 * 1024);
    tokio::spawn(run(theirs));
    let (reader, writer) = tokio::io::split(ours);
    RpcClient::start(reader, writer, MAX_FRAME_BYTES)
}

pub struct Acp(pub WriteHalf<DuplexStream>);

impl Acp {
    pub async fn send(&mut self, frame: Value) {
        // A closed worker ends the loop on its next read.
        let _ = self.0.write_all(format!("{frame}\n").as_bytes()).await;
    }

    pub async fn update(&mut self, session: &str, update: Value) {
        let params = json!({"sessionId": session, "update": update});
        self.send(json!({"jsonrpc": "2.0", "method": "session/update", "params": params}))
            .await;
    }
}
