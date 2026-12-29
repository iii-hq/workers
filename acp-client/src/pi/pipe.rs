//! The worker's side of pi's connection.

use crate::rpc::{Inbound, MAX_FRAME_BYTES, RpcClient};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, DuplexStream, WriteHalf};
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
    let (input, events) = mpsc::channel(MAX_LINES + 1);
    tokio::spawn(async move {
        while let Some(line) = queue.recv().await {
            if peer::write_line(&mut writer, &line).await.is_err() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        // Reserve one slot for the reason the connection ended.
        let mut active = true;
        peer::messages(reader, peer::MAX_LINE_BYTES, |event| {
            if active {
                active = enqueue(&input, Value::Object(event));
            }
        })
        .await;
    });
    (out, events)
}

fn enqueue(input: &Sender<Event>, event: Value) -> bool {
    if input.capacity() <= 1 {
        let _ = input.try_send(Err(FULL));
        return false;
    }
    input.try_send(Ok(event)).is_ok()
}

#[test]
fn the_last_slot_says_why_pi_stopped() {
    let (tx, mut rx) = mpsc::channel(2);
    assert!(enqueue(&tx, json!({"type":"agent_start"})));
    assert!(!enqueue(&tx, json!({"type":"agent_end"})));
    assert!(rx.try_recv().unwrap().is_ok());
    assert_eq!(rx.try_recv().unwrap(), Err(FULL));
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
