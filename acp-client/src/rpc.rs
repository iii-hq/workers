//! A JSON-RPC 2.0 client for an ACP agent over its stdio: one JSON object
//! per line. One reader task routes answers to their request by id and hands
//! the agent's notifications and handled requests to a receiver in arrival
//! order; one writer task drains an unbounded queue, so `notify` and
//! `respond` never wait.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::{oneshot, watch};

use crate::elicitation;

pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Requests from the agent that reach the receiver; any other method is
/// answered `-32601` by the reader task, and a question outside any session
/// `cancel`.
pub const HANDLED_REQUESTS: [&str; 2] = ["session/request_permission", elicitation::METHOD];

const METHOD_NOT_FOUND: i64 = -32601;
const INTERNAL_ERROR: i64 = -32603;

#[derive(Debug, Clone, PartialEq)]
pub enum RpcError {
    Remote {
        code: i64,
        message: String,
        data: Option<Value>,
    },
    Closed,
}

impl RpcError {
    /// ACP agents answer this code when they are not signed in.
    pub const AUTH_REQUIRED: i64 = -32000;

    pub fn is_auth_required(&self) -> bool {
        matches!(self, Self::Remote { code, .. } if *code == Self::AUTH_REQUIRED)
    }

    /// The agent's sentence when another client has the session open, or
    /// the whole error when that sentence is blank; `data.reason` is the
    /// only stable field.
    pub fn in_use(&self) -> Option<String> {
        match self {
            Self::Remote {
                message,
                data: Some(data),
                ..
            } if data["reason"] == "thread_active_writer" => {
                // The ACP SDK adds this prefix, not the agent.
                let sentence = message.strip_prefix("Invalid request: ").unwrap_or(message);
                // Blank still counts: the reason decides, and the agent still holds the session.
                Some(if sentence.trim().is_empty() {
                    self.to_string()
                } else {
                    sentence.to_string()
                })
            }
            _ => None,
        }
    }

    /// Reads a JSON-RPC error object; the message rule is `js_string_or`,
    /// copied from `provider-antigravity/src/acp.rs`.
    fn from_object(error: &Map<String, Value>) -> Self {
        let message = match error.get("message") {
            None | Some(Value::Null) => "agent error".to_string(),
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
        };
        Self::Remote {
            code: error
                .get("code")
                .and_then(Value::as_i64)
                .unwrap_or(INTERNAL_ERROR),
            message,
            data: error.get("data").cloned(),
        }
    }
}

impl std::fmt::Display for RpcError {
    /// `rpc_error_text`, copied from `provider-antigravity/src/acp.rs`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Remote {
                message,
                data: Some(data),
                ..
            } => write!(f, "{message} {data}"),
            Self::Remote { message, .. } => f.write_str(message),
            Self::Closed => f.write_str("the agent closed its output"),
        }
    }
}

impl std::error::Error for RpcError {}

/// A message the agent started.
#[derive(Debug, Clone, PartialEq)]
pub enum Inbound {
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// The answer to a `request_fenced` came here: what precedes the fence
    /// came before it.
    Fence,
}

type Answer = oneshot::Sender<Result<Value, RpcError>>;

struct Shared {
    next_id: AtomicU64,
    /// `None` once stdout hit EOF, so a later request fails at once instead
    /// of waiting for an answer that cannot come.
    pending: Mutex<Option<HashMap<u64, Answer>>>,
    /// The requests whose answer puts an `Inbound::Fence` in the receiver.
    fenced: Mutex<HashSet<u64>>,
    /// `None` after `close_input`.
    outbox: Mutex<Option<UnboundedSender<String>>>,
    eof: watch::Sender<bool>,
    dropped: AtomicU64,
}

impl Shared {
    fn send(&self, frame: Value) -> Result<(), RpcError> {
        let outbox = self.outbox.lock().unwrap();
        let outbox = outbox.as_ref().ok_or(RpcError::Closed)?;
        outbox
            .send(format!("{frame}\n"))
            .map_err(|_| RpcError::Closed)
    }

    fn drop_frame(&self) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
    }

    /// Routes one complete line.
    fn dispatch(&self, line: &[u8], inbound: &UnboundedSender<Inbound>) {
        let Ok(Value::Object(mut frame)) = serde_json::from_slice::<Value>(line) else {
            return self.drop_frame();
        };
        let params = frame.remove("params").unwrap_or(Value::Null);
        match (frame.remove("method"), frame.remove("id")) {
            (Some(Value::String(method)), None) => {
                let _ = inbound.send(Inbound::Notification { method, params });
            }
            (Some(Value::String(method)), Some(id)) => {
                // A question outside any session is answered here, since a
                // session-less wait (`initialize`, `auth/status`,
                // `session/new`) may be reading nothing. A question with a
                // sessionId goes on and is read once the current wait ends.
                if method == elicitation::METHOD && !params["sessionId"].is_string() {
                    let answer = elicitation::cancel();
                    let _ = self.send(json!({"jsonrpc": "2.0", "id": id, "result": answer}));
                } else if HANDLED_REQUESTS.contains(&method.as_str()) {
                    let _ = inbound.send(Inbound::Request { id, method, params });
                } else {
                    let error = json!({
                        "code": METHOD_NOT_FOUND,
                        "message": format!("Method not found: {method}"),
                    });
                    let _ = self.send(json!({"jsonrpc": "2.0", "id": id, "error": error}));
                }
            }
            (None, Some(id)) => {
                let answer = match frame.remove("error") {
                    Some(Value::Object(error)) => Err(RpcError::from_object(&error)),
                    _ => Ok(frame.remove("result").unwrap_or(Value::Null)),
                };
                // A miss is a late answer to a request whose caller gave up.
                let waiting = id.as_u64().and_then(|id| {
                    let mut pending = self.pending.lock().unwrap();
                    pending.as_mut()?.remove(&id)
                });
                // Before the answer, so its caller finds the fence queued.
                if id
                    .as_u64()
                    .is_some_and(|id| self.fenced.lock().unwrap().remove(&id))
                {
                    let _ = inbound.send(Inbound::Fence);
                }
                if let Some(waiting) = waiting {
                    let _ = waiting.send(answer);
                }
            }
            _ => self.drop_frame(),
        }
    }
}

#[derive(Clone)]
pub struct RpcClient {
    shared: Arc<Shared>,
}

impl RpcClient {
    pub fn start<R, W>(
        reader: R,
        writer: W,
        max_frame_bytes: usize,
    ) -> (RpcClient, UnboundedReceiver<Inbound>)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (outbox, queue) = mpsc::unbounded_channel();
        let (inbound, receiver) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            next_id: AtomicU64::new(1),
            pending: Mutex::new(Some(HashMap::new())),
            fenced: Mutex::new(HashSet::new()),
            outbox: Mutex::new(Some(outbox)),
            eof: watch::Sender::new(false),
            dropped: AtomicU64::new(0),
        });
        tokio::spawn(write_frames(writer, queue));
        tokio::spawn(read_frames(
            reader,
            shared.clone(),
            inbound,
            max_frame_bytes,
        ));
        (RpcClient { shared }, receiver)
    }

    /// No timeout inside: callers wrap `tokio::time::timeout`.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.send_request(method, params, false).await
    }

    /// `request`, whose answer also puts an `Inbound::Fence` in the
    /// receiver, so a caller can tell what the agent sent before the answer
    /// from what it sent after.
    pub async fn request_fenced(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.send_request(method, params, true).await
    }

    async fn send_request(
        &self,
        method: &str,
        params: Value,
        fenced: bool,
    ) -> Result<Value, RpcError> {
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        if fenced {
            self.shared.fenced.lock().unwrap().insert(id);
        }
        let (answer, waiting) = oneshot::channel();
        // Registered before the frame leaves, so a fast answer finds it.
        self.shared
            .pending
            .lock()
            .unwrap()
            .as_mut()
            .ok_or(RpcError::Closed)?
            .insert(id, answer);
        let frame = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Err(error) = self.shared.send(frame) {
            if let Some(pending) = self.shared.pending.lock().unwrap().as_mut() {
                pending.remove(&id);
            }
            self.shared.fenced.lock().unwrap().remove(&id);
            return Err(error);
        }
        waiting.await.unwrap_or(Err(RpcError::Closed))
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), RpcError> {
        self.shared
            .send(json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// Answers an `Inbound::Request`.
    pub fn respond(&self, id: Value, answer: Result<Value, RpcError>) -> Result<(), RpcError> {
        let frame = match answer {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(error) => {
                let (code, message, data) = match error {
                    RpcError::Remote {
                        code,
                        message,
                        data,
                    } => (code, message, data),
                    closed @ RpcError::Closed => (INTERNAL_ERROR, closed.to_string(), None),
                };
                let mut object = json!({"code": code, "message": message});
                if let Some(data) = data {
                    object["data"] = data;
                }
                json!({"jsonrpc": "2.0", "id": id, "error": object})
            }
        };
        self.shared.send(frame)
    }

    /// The writer is dropped once the queue drains: the agent sees EOF on stdin.
    pub fn close_input(&self) {
        self.shared.outbox.lock().unwrap().take();
    }

    /// True once the agent's stdout hit EOF.
    pub fn is_closed(&self) -> bool {
        *self.shared.eof.borrow()
    }

    pub async fn closed(&self) {
        // The sender lives in `shared`, which `self` holds, so this cannot fail.
        let _ = self.shared.eof.subscribe().wait_for(|eof| *eof).await;
    }

    pub fn dropped_frames(&self) -> u64 {
        self.shared.dropped.load(Ordering::Relaxed)
    }
}

/// Copied from the stdin writer task in `provider-antigravity/src/acp.rs`.
async fn write_frames<W: AsyncWrite + Unpin>(mut writer: W, mut queue: UnboundedReceiver<String>) {
    while let Some(frame) = queue.recv().await {
        // EPIPE when the agent dies; its exit is reported from stdout.
        if writer.write_all(frame.as_bytes()).await.is_err() || writer.flush().await.is_err() {
            return;
        }
    }
    let _ = writer.shutdown().await;
}

/// Reads at most `max_frame_bytes` plus the newline per chunk, as
/// `mcp-client/src/stdio.rs` does, so an over-limit line is skipped without
/// being buffered whole.
async fn read_frames<R: AsyncRead + Unpin>(
    reader: R,
    shared: Arc<Shared>,
    inbound: UnboundedSender<Inbound>,
    max_frame_bytes: usize,
) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    // Set while the line being read is longer than the chunk already seen.
    let mut rest_of_line = false;
    loop {
        buf.clear();
        let mut chunk = (&mut reader).take(max_frame_bytes as u64 + 1);
        match chunk.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let complete = buf.ends_with(b"\n");
        if std::mem::replace(&mut rest_of_line, !complete) {
            continue;
        }
        // A short line without a newline is the last one before EOF.
        if !complete && buf.len() > max_frame_bytes {
            shared.drop_frame();
        } else if !buf.trim_ascii().is_empty() {
            shared.dispatch(&buf, &inbound);
        }
    }
    // Before the requests fail, so a caller that sees `Closed` sees `is_closed`.
    shared.eof.send_replace(true);
    let pending = shared.pending.lock().unwrap().take().unwrap_or_default();
    for waiting in pending.into_values() {
        let _ = waiting.send(Err(RpcError::Closed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

    /// The agent's end of the two pipes.
    struct Agent {
        lines: Lines<BufReader<DuplexStream>>,
        out: DuplexStream,
    }

    impl Agent {
        async fn send_raw(&mut self, text: &str) {
            self.out.write_all(text.as_bytes()).await.unwrap();
        }

        async fn send(&mut self, frame: Value) {
            self.send_raw(&format!("{frame}\n")).await;
        }

        async fn next(&mut self) -> Value {
            let line = self.lines.next_line().await.unwrap().expect("a frame");
            serde_json::from_str(&line).unwrap()
        }
    }

    fn connect(max_frame_bytes: usize) -> (RpcClient, UnboundedReceiver<Inbound>, Agent) {
        let (client_out, agent_in) = tokio::io::duplex(1 << 16);
        let (agent_out, client_in) = tokio::io::duplex(1 << 16);
        let (client, inbound) = RpcClient::start(client_in, client_out, max_frame_bytes);
        let agent = Agent {
            lines: BufReader::new(agent_in).lines(),
            out: agent_out,
        };
        (client, inbound, agent)
    }

    #[test]
    fn in_use_reads_the_reason_the_agent_gives() {
        let error = |message: &str, data: Option<Value>| RpcError::Remote {
            code: -32600,
            message: message.into(),
            data,
        };
        let held = json!({"reason": "thread_active_writer", "threadId": "t"});
        assert_eq!(
            error("Invalid request: busy", Some(held.clone()))
                .in_use()
                .as_deref(),
            Some("busy")
        );
        assert_eq!(
            error("busy", Some(held.clone())).in_use().as_deref(),
            Some("busy")
        );
        for blank in [
            error("Invalid request: ", Some(held.clone())),
            error("", Some(held)),
        ] {
            let sentence = blank.in_use();
            assert_eq!(sentence, Some(blank.to_string()));
            assert!(!sentence.unwrap().trim().is_empty());
        }
        assert_eq!(
            error("busy", Some(json!({"reason": "archived"}))).in_use(),
            None
        );
        assert_eq!(
            error("busy", Some(json!({"details": "session t is archived."}))).in_use(),
            None
        );
        assert_eq!(
            error("busy", Some(json!("thread_active_writer"))).in_use(),
            None
        );
        assert_eq!(error("busy", None).in_use(), None);
        assert_eq!(RpcError::Closed.in_use(), None);
    }

    #[tokio::test]
    async fn answers_reach_their_request_by_id_out_of_order() {
        let (client, _inbound, mut agent) = connect(MAX_FRAME_BYTES);
        let script = async {
            let a = agent.next().await;
            let b = agent.next().await;
            for frame in [b, a] {
                agent
                    .send(json!({"jsonrpc": "2.0", "id": frame["id"], "result": frame["method"]}))
                    .await;
            }
        };
        let (first, second, ()) = tokio::join!(
            client.request("first", json!({})),
            client.request("second", json!({})),
            script
        );
        assert_eq!(first, Ok(json!("first")));
        assert_eq!(second, Ok(json!("second")));
    }

    #[tokio::test]
    async fn a_remote_error_keeps_its_code() {
        let (client, _inbound, mut agent) = connect(MAX_FRAME_BYTES);
        let script = async {
            let frame = agent.next().await;
            assert_eq!(frame["id"], json!(1));
            agent
                .send(json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32000, "message": "Authentication required"}}))
                .await;
        };
        let (answer, ()) = tokio::join!(client.request("session/new", json!({})), script);
        let error = answer.unwrap_err();
        assert_eq!(
            error,
            RpcError::Remote {
                code: -32000,
                message: "Authentication required".into(),
                data: None
            }
        );
        assert!(error.is_auth_required());
        assert_eq!(error.to_string(), "Authentication required");
        let with_data = RpcError::Remote {
            code: 1,
            message: "bad".into(),
            data: Some(json!({"why": "x"})),
        };
        assert_eq!(with_data.to_string(), r#"bad {"why":"x"}"#);
        assert!(!with_data.is_auth_required());
        assert_eq!(RpcError::Closed.to_string(), "the agent closed its output");
    }

    #[tokio::test]
    async fn a_fenced_answer_splits_what_came_before_it_from_what_came_after() {
        let (client, mut inbound, mut agent) = connect(MAX_FRAME_BYTES);
        let note =
            |n: u64| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"n": n}});
        let script = async {
            let frame = agent.next().await;
            agent.send(note(1)).await;
            agent
                .send(json!({"jsonrpc": "2.0", "id": frame["id"], "result": {}}))
                .await;
            agent.send(note(2)).await;
            let frame = agent.next().await;
            agent
                .send(json!({"jsonrpc": "2.0", "id": frame["id"], "result": {}}))
                .await;
            agent.send(note(3)).await;
        };
        let requests = async {
            let fenced = client.request_fenced("session/load", json!({})).await;
            (fenced, client.request("session/prompt", json!({})).await)
        };
        let ((fenced, plain), ()) = tokio::join!(requests, script);
        assert_eq!((fenced, plain), (Ok(json!({})), Ok(json!({}))));
        let mut seen = Vec::new();
        for _ in 0..4 {
            seen.push(match inbound.recv().await.unwrap() {
                Inbound::Notification { params, .. } => params["n"].clone(),
                Inbound::Fence => json!("fence"),
                other => panic!("{other:?}"),
            });
        }
        // Only the fenced request's answer puts a fence in.
        assert_eq!(seen, [json!(1), json!("fence"), json!(2), json!(3)]);
    }

    #[tokio::test]
    async fn notifications_and_permission_requests_arrive_in_order() {
        let (_client, mut inbound, mut agent) = connect(MAX_FRAME_BYTES);
        let update = json!({"sessionId": "s", "update": {"sessionUpdate": "agent_message_chunk"}});
        agent
            .send(json!({"jsonrpc": "2.0", "method": "session/update", "params": update}))
            .await;
        agent
            .send(json!({"jsonrpc": "2.0", "id": "p1", "method": "session/request_permission", "params": {"sessionId": "s"}}))
            .await;
        agent
            .send(json!({"jsonrpc": "2.0", "method": "session/update", "params": update}))
            .await;
        let notification = Inbound::Notification {
            method: "session/update".into(),
            params: update.clone(),
        };
        assert_eq!(inbound.recv().await, Some(notification.clone()));
        assert_eq!(
            inbound.recv().await,
            Some(Inbound::Request {
                id: json!("p1"),
                method: "session/request_permission".into(),
                params: json!({"sessionId": "s"}),
            })
        );
        assert_eq!(inbound.recv().await, Some(notification));
    }

    #[tokio::test]
    async fn respond_writes_the_answer_with_the_agents_id() {
        let (client, _inbound, mut agent) = connect(MAX_FRAME_BYTES);
        let outcome = json!({"outcome": {"outcome": "cancelled"}});
        client.respond(json!("p1"), Ok(outcome.clone())).unwrap();
        assert_eq!(
            agent.next().await,
            json!({"jsonrpc": "2.0", "id": "p1", "result": outcome})
        );
        let refusal = RpcError::Remote {
            code: -32602,
            message: "no".into(),
            data: None,
        };
        client.respond(json!(3), Err(refusal)).unwrap();
        assert_eq!(
            agent.next().await,
            json!({"jsonrpc": "2.0", "id": 3, "error": {"code": -32602, "message": "no"}})
        );
    }

    #[tokio::test]
    async fn unhandled_agent_requests_get_minus_32601() {
        let (_client, mut inbound, mut agent) = connect(MAX_FRAME_BYTES);
        agent
            .send(json!({"jsonrpc": "2.0", "id": 7, "method": "fs/read_text_file", "params": {"path": "/etc/passwd"}}))
            .await;
        let answer = agent.next().await;
        assert_eq!(answer["jsonrpc"], json!("2.0"));
        assert_eq!(answer["id"], json!(7));
        assert_eq!(answer["error"]["code"], json!(-32601));
        // The next frame is the first thing the receiver sees.
        agent
            .send(json!({"jsonrpc": "2.0", "method": "session/update", "params": {}}))
            .await;
        assert_eq!(
            inbound.recv().await,
            Some(Inbound::Notification {
                method: "session/update".into(),
                params: json!({}),
            })
        );
    }

    #[tokio::test]
    async fn elicitation_requests_reach_the_receiver() {
        let (_client, mut inbound, mut agent) = connect(MAX_FRAME_BYTES);
        let params = json!({"sessionId": "s", "mode": "form"});
        agent
            .send(json!({"jsonrpc": "2.0", "id": "e1", "method": "elicitation/create", "params": params}))
            .await;
        let handed = tokio::time::timeout(std::time::Duration::from_secs(5), inbound.recv());
        assert_eq!(
            handed.await.expect("handed over, not answered -32601"),
            Some(Inbound::Request {
                id: json!("e1"),
                method: "elicitation/create".into(),
                params,
            })
        );
    }

    #[tokio::test]
    async fn a_question_outside_a_session_is_cancelled_by_the_reader() {
        let (_client, mut inbound, mut agent) = connect(MAX_FRAME_BYTES);
        agent
            .send(json!({"jsonrpc": "2.0", "id": "e0", "method": "elicitation/create", "params": {"mode": "form", "requestId": 4}}))
            .await;
        assert_eq!(
            agent.next().await,
            json!({"jsonrpc": "2.0", "id": "e0", "result": {"action": "cancel"}})
        );
        // The next frame is the first thing the receiver sees.
        agent
            .send(json!({"jsonrpc": "2.0", "method": "session/update", "params": {}}))
            .await;
        assert_eq!(
            inbound.recv().await,
            Some(Inbound::Notification {
                method: "session/update".into(),
                params: json!({}),
            })
        );
    }

    #[tokio::test]
    async fn eof_fails_every_pending_request_and_ends_the_receiver() {
        let (client, mut inbound, mut agent) = connect(MAX_FRAME_BYTES);
        let script = async move {
            agent.next().await;
            agent.next().await;
            drop(agent);
        };
        let (first, second, ()) = tokio::join!(
            client.request("a", json!({})),
            client.request("b", json!({})),
            script
        );
        assert_eq!(first, Err(RpcError::Closed));
        assert_eq!(second, Err(RpcError::Closed));
        assert_eq!(inbound.recv().await, None);
        client.closed().await;
        assert!(client.is_closed());
        // A request made after the end fails at once instead of waiting forever.
        assert_eq!(client.request("c", json!({})).await, Err(RpcError::Closed));
    }

    #[tokio::test]
    async fn non_json_and_oversized_lines_are_dropped_and_counted() {
        let (client, _inbound, mut agent) = connect(64);
        let script = async {
            agent.next().await;
            agent.send_raw("hello\n").await;
            // A real answer, but over the limit: it must not resolve the request.
            let long = "x".repeat(100);
            agent
                .send(json!({"jsonrpc": "2.0", "id": 1, "result": long}))
                .await;
            agent
                .send(json!({"jsonrpc": "2.0", "id": 1, "result": "ok"}))
                .await;
        };
        let (answer, ()) = tokio::join!(client.request("a", json!({})), script);
        assert_eq!(answer, Ok(json!("ok")));
        assert_eq!(client.dropped_frames(), 2);
    }

    #[tokio::test]
    async fn notify_writes_a_frame_without_id() {
        let (client, _inbound, mut agent) = connect(MAX_FRAME_BYTES);
        client
            .notify("session/cancel", json!({"sessionId": "s"}))
            .unwrap();
        assert_eq!(
            agent.next().await,
            json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s"}})
        );
    }

    #[tokio::test]
    async fn close_input_gives_the_agent_eof_and_later_writes_fail() {
        let (client, _inbound, mut agent) = connect(MAX_FRAME_BYTES);
        client.notify("last", json!({})).unwrap();
        client.close_input();
        assert_eq!(agent.next().await["method"], json!("last"));
        assert_eq!(agent.lines.next_line().await.unwrap(), None);
        assert_eq!(client.notify("late", json!({})), Err(RpcError::Closed));
        assert_eq!(
            client.request("late", json!({})).await,
            Err(RpcError::Closed)
        );
    }
}
