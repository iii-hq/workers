//! The pipes shared by the worker's in-process ACP adapters.

use serde_json::{Map, Value, json};
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, DuplexStream,
    WriteHalf,
};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::rpc::{Inbound, MAX_FRAME_BYTES, RpcClient};

pub const MAX_LINE_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_BAD_LINES: usize = 100;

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

pub async fn write_lines<W: AsyncWrite + Unpin>(
    mut writer: W,
    mut queue: UnboundedReceiver<String>,
) {
    while let Some(line) = queue.recv().await {
        if writer.write_all(line.as_bytes()).await.is_err() || writer.flush().await.is_err() {
            return;
        }
    }
    let _ = writer.shutdown().await;
}

/// Split only at LF. A line over the limit ends the connection, since
/// skipping a reply would leave its caller waiting forever.
pub async fn read_lines<R: AsyncRead + Unpin>(
    reader: R,
    limit: usize,
    mut receive: impl FnMut(Map<String, Value>),
) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let mut bad = 0;
    while bad < MAX_BAD_LINES {
        line.clear();
        let mut chunk = (&mut reader).take(limit as u64 + 1);
        match chunk.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) if line.len() > limit => {
                tracing::error!(
                    limit,
                    "agent wrote a line over the limit, so its connection ends"
                );
                break;
            }
            Ok(_) => {}
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        match serde_json::from_slice(&line) {
            Ok(Value::Object(message)) => {
                bad = 0;
                receive(message);
            }
            _ => {
                bad += 1;
                tracing::warn!(
                    bytes = line.len(),
                    "skipped an agent line that is no message"
                );
            }
        }
    }
}
