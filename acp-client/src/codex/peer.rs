//! The two directions of a connection to Codex's app server. One task reads
//! and routes each answer to its request, and hands what Codex starts to one
//! receiver in the order it came. The reader never waits for whoever handles
//! a message, so a handler may send a request and wait for its answer.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;

/// A longer line ends the connection: its answer or item would be lost, and
/// whoever waits for it would wait for ever.
pub const MAX_LINE_BYTES: usize = 128 * 1024 * 1024;
/// So many lines in a row that are no message: it is not Codex talking.
const MAX_BAD_LINES: usize = 100;

const METHOD_NOT_FOUND: i64 = -32601;

/// What Codex starts by itself.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Notification {
        method: String,
        params: Value,
    },
    /// Codex waits for [`Peer::answer`] or [`Peer::refuse`]: without either
    /// its turn hangs.
    Request {
        id: Value,
        method: String,
        params: Value,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum PeerError {
    /// Codex refused the request.
    Refused {
        code: i64,
        message: String,
        data: Option<Value>,
    },
    /// No answer in time. Codex may have acted on the request all the same,
    /// so it is never sent again.
    Unanswered { method: String },
    /// An answer in a form this worker doesn't know.
    Unreadable { method: String },
    /// The connection is gone.
    Closed,
}

impl std::fmt::Display for PeerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused { message, .. } => f.write_str(message),
            Self::Unanswered { method } => write!(f, "Codex did not answer {method} in time"),
            Self::Unreadable { method } => {
                write!(
                    f,
                    "Codex answered {method} in a form this worker doesn't know"
                )
            }
            Self::Closed => f.write_str("Codex closed the connection"),
        }
    }
}

impl std::error::Error for PeerError {}

type Waiting = oneshot::Sender<Result<Value, PeerError>>;

struct Shared {
    next_id: AtomicU64,
    /// `None` once the connection is gone, so a later request fails at once.
    waiting: Mutex<Option<HashMap<u64, Waiting>>>,
    /// `None` after [`Peer::close`].
    outbox: Mutex<Option<UnboundedSender<String>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Forgets a request once nobody waits for it: answered, out of time, or its
/// caller gone.
struct Forget<'a> {
    shared: &'a Shared,
    id: u64,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        if let Some(waiting) = lock(&self.shared.waiting).as_mut() {
            waiting.remove(&self.id);
        }
    }
}

#[derive(Clone)]
pub struct Peer {
    shared: Arc<Shared>,
}

impl Peer {
    /// `reader` is Codex's stdout, `writer` its stdin. The receiver ends when
    /// the connection does.
    pub fn start<R, W>(reader: R, writer: W) -> (Peer, UnboundedReceiver<Event>)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Self::with_limit(reader, writer, MAX_LINE_BYTES)
    }

    fn with_limit<R, W>(reader: R, writer: W, limit: usize) -> (Peer, UnboundedReceiver<Event>)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (outbox, queue) = mpsc::unbounded_channel();
        let (events, receiver) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            next_id: AtomicU64::new(1),
            waiting: Mutex::new(Some(HashMap::new())),
            outbox: Mutex::new(Some(outbox)),
        });
        tokio::spawn(write_lines(writer, queue));
        tokio::spawn(read_lines(reader, shared.clone(), events, limit));
        (Peer { shared }, receiver)
    }

    /// Sends a request and waits for its answer, at most `limit`.
    pub async fn request(
        &self,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<Value, PeerError> {
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let (answer, waiting) = oneshot::channel();
        // Registered before the line leaves, so a fast answer finds it.
        lock(&self.shared.waiting)
            .as_mut()
            .ok_or(PeerError::Closed)?
            .insert(id, answer);
        let _forget = Forget {
            shared: &self.shared,
            id,
        };
        self.send(json!({"id": id, "method": method, "params": params}))?;
        match tokio::time::timeout(limit, waiting).await {
            Ok(answer) => answer.unwrap_or(Err(PeerError::Closed)),
            Err(_) => Err(PeerError::Unanswered {
                method: method.to_string(),
            }),
        }
    }

    pub fn notify(&self, method: &str) -> Result<(), PeerError> {
        self.send(json!({"method": method}))
    }

    /// Answers an [`Event::Request`].
    pub fn answer(&self, id: Value, result: Value) -> Result<(), PeerError> {
        self.send(json!({"id": id, "result": result}))
    }

    /// Answers a request this worker has no way to serve.
    pub fn refuse(&self, id: Value, method: &str) -> Result<(), PeerError> {
        let message = format!("{method} is not supported by this client");
        self.send(json!({"id": id, "error": {"code": METHOD_NOT_FOUND, "message": message}}))
    }

    /// Codex sees the end of its input once what was sent is written.
    pub fn close(&self) {
        lock(&self.shared.outbox).take();
    }

    fn send(&self, message: Value) -> Result<(), PeerError> {
        let outbox = lock(&self.shared.outbox);
        let outbox = outbox.as_ref().ok_or(PeerError::Closed)?;
        outbox
            .send(format!("{message}\n"))
            .map_err(|_| PeerError::Closed)
    }
}

async fn write_lines<W: AsyncWrite + Unpin>(mut writer: W, mut queue: UnboundedReceiver<String>) {
    while let Some(line) = queue.recv().await {
        // A broken pipe: Codex is gone, which its output says too.
        if write_line(&mut writer, &line).await.is_err() {
            return;
        }
    }
    let _ = writer.shutdown().await;
}

pub(crate) async fn write_line<W: AsyncWrite + Unpin>(
    writer: &mut W,
    line: &str,
) -> std::io::Result<()> {
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await
}

async fn read_lines<R: AsyncRead + Unpin>(
    reader: R,
    shared: Arc<Shared>,
    events: UnboundedSender<Event>,
    limit: usize,
) {
    messages(reader, limit, |message| route(message, &shared, &events)).await;
    // Nothing more is read, so nothing more is sent: Codex sees the end.
    lock(&shared.outbox).take();
    let waiting = lock(&shared.waiting).take().unwrap_or_default();
    for answer in waiting.into_values() {
        let _ = answer.send(Err(PeerError::Closed));
    }
}

/// Read LF-delimited JSON objects, also used by pi's RPC connection.
pub(crate) async fn messages<R: AsyncRead + Unpin>(
    reader: R,
    limit: usize,
    mut receive: impl FnMut(Map<String, Value>),
) {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let mut bad = 0;
    while bad < MAX_BAD_LINES {
        line.clear();
        // One byte more than allowed tells a full line from one too long.
        let mut chunk = (&mut reader).take(limit as u64 + 1);
        let read = chunk.read_until(b'\n', &mut line).await;
        match read {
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

fn route(mut message: Map<String, Value>, shared: &Shared, events: &UnboundedSender<Event>) {
    let id = message.remove("id");
    if let Some(Value::String(method)) = message.remove("method") {
        let params = message.remove("params").unwrap_or(Value::Null);
        let _ = events.send(match id {
            Some(id) => Event::Request { id, method, params },
            None => Event::Notification { method, params },
        });
        return;
    }
    let waiting = id.as_ref().and_then(Value::as_u64).and_then(|id| {
        let mut waiting = lock(&shared.waiting);
        waiting.as_mut()?.remove(&id)
    });
    // A miss is a late answer to a request nobody waits for any more.
    if let Some(waiting) = waiting {
        let _ = waiting.send(match message.remove("error") {
            Some(error) => Err(PeerError::Refused {
                code: error["code"].as_i64().unwrap_or_default(),
                message: error["message"].as_str().unwrap_or_default().to_string(),
                data: error.get("data").cloned(),
            }),
            None => Ok(message.remove("result").unwrap_or(Value::Null)),
        });
    }
}

#[cfg(test)]
pub(super) mod tests {
    use tokio::io::{DuplexStream, Lines};

    use super::*;

    pub(crate) const SOON: Duration = Duration::from_secs(5);

    /// Codex's end of a connection.
    pub(crate) struct Fake {
        lines: Lines<BufReader<DuplexStream>>,
        out: DuplexStream,
    }

    impl Fake {
        /// The next message this worker sent.
        pub(crate) async fn next(&mut self) -> Value {
            let line = tokio::time::timeout(SOON, self.lines.next_line()).await;
            let line = line.expect("a message in time").unwrap().expect("a line");
            serde_json::from_str(&line).unwrap()
        }

        /// Waits for the end of this worker's messages.
        pub(crate) async fn gone(&mut self) {
            while let Ok(Some(_)) = self.lines.next_line().await {}
        }

        pub(crate) async fn write(&mut self, text: &str) {
            self.out.write_all(text.as_bytes()).await.unwrap();
        }

        pub(crate) async fn send(&mut self, message: Value) {
            self.write(&format!("{message}\n")).await;
        }
    }

    pub(crate) fn connect(limit: usize) -> (Peer, UnboundedReceiver<Event>, Fake) {
        let (ours_out, theirs_in) = tokio::io::duplex(1 << 16);
        let (theirs_out, ours_in) = tokio::io::duplex(1 << 16);
        let (peer, events) = Peer::with_limit(ours_in, ours_out, limit);
        let fake = Fake {
            lines: BufReader::new(theirs_in).lines(),
            out: theirs_out,
        };
        (peer, events, fake)
    }

    /// How many requests wait; `None` once the connection is gone.
    fn waits_for(peer: &Peer) -> Option<usize> {
        lock(&peer.shared.waiting).as_ref().map(HashMap::len)
    }

    #[tokio::test]
    async fn answers_find_their_request_in_any_order() {
        let (peer, _events, mut codex) = connect(MAX_LINE_BYTES);
        let (first, second, ()) = tokio::join!(
            peer.request("a", json!({"n": 1}), SOON),
            peer.request("b", json!({}), SOON),
            async {
                let (a, b) = (codex.next().await, codex.next().await);
                assert_eq!((&a["method"], &a["params"]["n"]), (&json!("a"), &json!(1)));
                // The protocol has no `jsonrpc` field.
                assert!(a.get("jsonrpc").is_none());
                let refusal = json!({"code": -32600, "message": "no", "data": {"why": "x"}});
                codex.send(json!({"id": b["id"], "error": refusal})).await;
                codex.send(json!({"id": a["id"], "result": "one"})).await;
            }
        );
        assert_eq!(first, Ok(json!("one")));
        let refused = PeerError::Refused {
            code: -32600,
            message: "no".into(),
            data: Some(json!({"why": "x"})),
        };
        assert_eq!(second, Err(refused));
    }

    #[tokio::test]
    async fn what_codex_starts_comes_in_order_and_can_be_answered() {
        let (peer, mut events, mut codex) = connect(MAX_LINE_BYTES);
        codex
            .send(json!({"method": "one", "params": {"n": 1}}))
            .await;
        codex
            .send(json!({"id": "r1", "method": "ask", "params": {}}))
            .await;
        codex.send(json!({"id": 7, "method": "unknown"})).await;
        let one = Event::Notification {
            method: "one".into(),
            params: json!({"n": 1}),
        };
        assert_eq!(events.recv().await, Some(one));
        let Some(Event::Request { id, method, .. }) = events.recv().await else {
            panic!("the request comes second");
        };
        assert_eq!((&id, method.as_str()), (&json!("r1"), "ask"));
        peer.answer(id, json!({"decision": "accept"})).unwrap();
        let answer = json!({"id": "r1", "result": {"decision": "accept"}});
        assert_eq!(codex.next().await, answer);
        let Some(Event::Request { id, method, params }) = events.recv().await else {
            panic!("the unknown request comes third");
        };
        assert_eq!(params, Value::Null);
        peer.refuse(id, &method).unwrap();
        let refusal = codex.next().await;
        assert_eq!(
            (&refusal["id"], &refusal["error"]["code"]),
            (&json!(7), &json!(-32601))
        );
    }

    #[tokio::test]
    async fn a_request_without_an_answer_says_so_and_a_late_one_is_ignored() {
        let (peer, _events, mut codex) = connect(MAX_LINE_BYTES);
        let result = peer.request("turn/start", json!({}), Duration::from_millis(20));
        let unanswered = PeerError::Unanswered {
            method: "turn/start".into(),
        };
        assert_eq!(result.await, Err(unanswered));
        assert_eq!(waits_for(&peer), Some(0));
        let late = codex.next().await["id"].clone();
        codex.send(json!({"id": late, "result": "late"})).await;
        let (next, ()) = tokio::join!(peer.request("b", json!({}), SOON), async {
            let id = codex.next().await["id"].clone();
            codex.send(json!({"id": id, "result": "mine"})).await;
        });
        assert_eq!(next, Ok(json!("mine")));
    }

    #[tokio::test]
    async fn a_request_whose_caller_is_gone_is_forgotten() {
        let (peer, _events, mut codex) = connect(MAX_LINE_BYTES);
        let mut request = Box::pin(peer.request("a", json!({}), SOON));
        tokio::select! {
            _ = &mut request => panic!("nobody answers"),
            _ = codex.next() => {}
        }
        assert_eq!(waits_for(&peer), Some(1));
        drop(request);
        assert_eq!(waits_for(&peer), Some(0));
    }

    #[tokio::test]
    async fn a_gone_connection_fails_the_waiting_and_the_later_request() {
        let (peer, mut events, mut codex) = connect(MAX_LINE_BYTES);
        let (waiting, ()) = tokio::join!(peer.request("a", json!({}), SOON), async {
            codex.next().await;
            drop(codex);
        });
        assert_eq!(waiting, Err(PeerError::Closed));
        assert_eq!(events.recv().await, None);
        let later = peer.request("b", json!({}), SOON).await;
        assert_eq!(later, Err(PeerError::Closed));
        assert_eq!(peer.notify("c"), Err(PeerError::Closed));
    }

    #[tokio::test]
    async fn lines_that_are_no_message_are_skipped_until_there_are_too_many() {
        let (_peer, mut events, mut codex) = connect(MAX_LINE_BYTES);
        let bad = "no json\n[1]\n\n".repeat(30);
        codex.write(&bad).await;
        codex.send(json!({"method": "still here"})).await;
        assert!(matches!(
            events.recv().await,
            Some(Event::Notification { .. })
        ));
        codex.write(&"x\n".repeat(MAX_BAD_LINES)).await;
        assert_eq!(events.recv().await, None);
    }

    #[tokio::test]
    async fn a_line_over_the_limit_ends_the_connection() {
        let (peer, mut events, mut codex) = connect(64);
        let (waiting, ()) = tokio::join!(peer.request("a", json!({}), SOON), async {
            let id = codex.next().await["id"].clone();
            codex
                .send(json!({"id": id, "result": "y".repeat(100)}))
                .await;
        });
        assert_eq!(waiting, Err(PeerError::Closed));
        assert_eq!(events.recv().await, None);
    }
}
