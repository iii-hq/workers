//! The worker's side of pi's connection.

use crate::rpc::{Inbound, MAX_FRAME_BYTES, RpcClient};
use serde_json::{Value, json};
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, DuplexStream,
    WriteHalf,
};
use tokio::sync::mpsc::{self, Receiver, Sender, UnboundedReceiver};

use crate::codex::peer;

pub(super) type Event = Result<Value, &'static str>;

pub(super) const MAX_LINES: usize = 256;
pub(super) const FULL: &str = "Too many messages waiting for pi. The connection was closed.";

pub(super) fn lines<R, W>(reader: R, mut writer: W) -> (Sender<String>, Receiver<Event>)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (out, mut queue) = mpsc::channel::<String>(MAX_LINES);
    let (input, events) = mpsc::channel(MAX_LINES);
    tokio::spawn(async move {
        while let Some(line) = queue.recv().await {
            if peer::write_line(&mut writer, &line).await.is_err() {
                break;
            }
        }
    });
    tokio::spawn(read_lines(reader, input, peer::MAX_LINE_BYTES));
    (out, events)
}

/// Only the reader waits for queue space. The bridge sends requests to a
/// separate writer and keeps draining events while pi prepares an answer.
async fn read_lines(reader: impl AsyncRead + Unpin, input: Sender<Event>, limit: usize) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let mut bad = 0;
    loop {
        line.clear();
        let mut chunk = (&mut reader).take(limit as u64 + 1);
        match chunk.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => return,
            Ok(_) if line.len() > limit => {
                let _ = input
                    .send(Err(
                        "pi wrote a line that was too long. The connection was closed.",
                    ))
                    .await;
                return;
            }
            Ok(_) => {}
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        if let Ok(message @ Value::Object(_)) = serde_json::from_slice(&line) {
            bad = 0;
            if input.send(Ok(message)).await.is_err() {
                return;
            }
        } else {
            tracing::warn!(bytes = line.len(), "skipped a pi line that is no message");
            bad += 1;
            if bad >= peer::MAX_BAD_LINES {
                let _ = input
                    .send(Err(
                        "pi wrote too many invalid lines. The connection was closed.",
                    ))
                    .await;
                return;
            }
        }
    }
}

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

/// Waiting for a slow reader must not relax the wire limits.
#[tokio::test]
async fn only_consecutive_bad_lines_or_an_oversized_line_end_the_stream() {
    let (tx, mut rx) = mpsc::channel(4);
    let bad = "oops\n".repeat(peer::MAX_BAD_LINES - 1);
    let lines = format!("{bad}\n{{}}\n{bad}[]\n{{}}\n");
    read_lines(lines.as_bytes(), tx, 5).await;
    assert_eq!(rx.recv().await, Some(Ok(json!({}))));
    assert!(rx.recv().await.unwrap().unwrap_err().contains("invalid"));
    assert_eq!(rx.recv().await, None);

    let (tx, mut rx) = mpsc::channel(2);
    read_lines(&b"{}\n{    }\n"[..], tx, 3).await;
    assert_eq!(rx.recv().await, Some(Ok(json!({}))));
    assert!(rx.recv().await.unwrap().unwrap_err().contains("too long"));
}
