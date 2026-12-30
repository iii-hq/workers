//! A JSON-RPC 2.0 client for an ACP agent over its stdio: one JSON object
//! per line. One reader task routes answers to their request by id and hands
//! the agent's notifications and handled requests to a receiver in arrival
//! order; one writer task drains an unbounded queue, so `notify` and
//! `respond` never wait.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender, WeakUnboundedSender};
use tokio::sync::{oneshot, watch};

use crate::elicitation;
use crate::key::Key;
use crate::wire::{Frame, Normalizer, Wire};

pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Requests from the agent that reach the receiver; any other method is
/// answered `-32601` by the reader task, and a question outside any session
/// `cancel`, but a link on a connection that `take_links`.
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

    /// The agent has no such method at all.
    pub fn is_unknown_method(&self) -> bool {
        matches!(self, Self::Remote { code, .. } if *code == METHOD_NOT_FOUND)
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
    pub(crate) fn from_object(error: &Map<String, Value>) -> Self {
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
    /// The agent's message, then its data: as the text it is when it is only
    /// a text (a string, or `{"details": "..."}` as ACP's SDK sends), else
    /// as JSON.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Remote {
                message,
                data: Some(data),
                ..
            } => {
                let text = match data {
                    Value::String(text) => Some(text.as_str()),
                    Value::Object(object) if object.len() == 1 => {
                        object.get("details").and_then(Value::as_str)
                    }
                    _ => None,
                };
                match text.filter(|text| !text.trim().is_empty()) {
                    Some(text) => write!(f, "{message}: {text}"),
                    None => write!(f, "{message} {data}"),
                }
            }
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
    /// The answer to the `request_fenced` with this id came here: what
    /// precedes the fence came before it.
    Fence(u64),
    /// A v2 `state_update` of `session_id`, raw.
    State {
        session_id: String,
        state: Value,
    },
    /// A v2 `replay_complete` of `session_id`.
    ReplayComplete {
        session_id: String,
    },
}

type Answer = oneshot::Sender<Result<Value, RpcError>>;

/// A request waiting for its answer, with what reading the answer needs.
struct Pending {
    answer: Answer,
    method: String,
    /// The request's `sessionId`.
    session: Option<String>,
    /// An `initialize` that offered ACP v2.
    offers_v2: bool,
}

struct Shared {
    next_id: AtomicU64,
    /// `None` once stdout hit EOF, so a later request fails at once instead
    /// of waiting for an answer that cannot come.
    pending: Mutex<Option<HashMap<u64, Pending>>>,
    /// Set once the agent took an offer of ACP v2: what it sends is read
    /// through this, by the reader and the sender alike.
    v2: Mutex<Option<Normalizer>>,
    /// An offer of ACP v2 was answered with version 1 or an error.
    refused_v2: AtomicBool,
    /// A link question outside any session reaches the receiver; only a sign-in's connection sets it.
    links: AtomicBool,
    /// The requests whose answer puts an `Inbound::Fence` in the receiver.
    fenced: Mutex<HashSet<u64>>,
    /// `None` after `close_input`.
    outbox: Mutex<Option<UnboundedSender<String>>>,
    /// Given to the agent right after its `initialize`, and gone from here then.
    key: Mutex<Option<Key>>,
    eof: watch::Sender<bool>,
    dropped: AtomicU64,
    /// The reader's queue, weak so its end still closes the receiver.
    inbound: WeakUnboundedSender<Inbound>,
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
            (Some(Value::String(method)), id) => {
                let frame = match id {
                    None => Frame::Notification { method, params },
                    Some(id) => Frame::Request { id, method, params },
                };
                let frames = match self.v2.lock().unwrap().as_mut() {
                    Some(v2) => v2.inbound(frame, tokio::time::Instant::now()),
                    None => vec![frame],
                };
                for frame in frames {
                    self.route(frame, inbound);
                }
            }
            (None, Some(id)) => {
                let mut answer = match frame.remove("error") {
                    Some(Value::Object(error)) => Err(RpcError::from_object(&error)),
                    _ => Ok(frame.remove("result").unwrap_or(Value::Null)),
                };
                // A miss is a late answer to a request whose caller gave up.
                let waiting = id.as_u64().and_then(|id| {
                    let mut pending = self.pending.lock().unwrap();
                    pending.as_mut()?.remove(&id)
                });
                if waiting.as_ref().is_some_and(|w| w.offers_v2) {
                    answer = self.agree(answer);
                }
                // What the answer brings goes before it and its fence.
                let before = match (self.v2.lock().unwrap().as_mut(), &waiting) {
                    (Some(v2), Some(w)) => {
                        v2.answer(&w.method, w.session.as_deref(), answer.as_mut().ok())
                    }
                    _ => vec![],
                };
                for frame in before {
                    self.route(frame, inbound);
                }
                // Before the answer, so its caller finds the fence queued.
                if let Some(id) = id
                    .as_u64()
                    .filter(|id| self.fenced.lock().unwrap().remove(id))
                {
                    let _ = inbound.send(Inbound::Fence(id));
                }
                if let Some(waiting) = waiting {
                    let _ = waiting.answer.send(answer);
                }
            }
            _ => self.drop_frame(),
        }
    }

    /// One message the agent started, in v1 shape, to the receiver or answered here.
    fn route(&self, frame: Frame, inbound: &UnboundedSender<Inbound>) {
        let message = match frame {
            Frame::Notification { method, params } => Inbound::Notification { method, params },
            Frame::Request { id, method, params } => {
                // A question outside any session is answered here, since a
                // session-less wait (`initialize`, `auth/status`,
                // `session/new`) may be reading nothing. A question with a
                // sessionId goes on and is read once the current wait ends.
                let link = self.links.load(Ordering::Relaxed) && params["mode"] == "url";
                if method == elicitation::METHOD && !params["sessionId"].is_string() && !link {
                    let answer = elicitation::cancel();
                    let _ = self.send(json!({"jsonrpc": "2.0", "id": id, "result": answer}));
                    return;
                }
                if !HANDLED_REQUESTS.contains(&method.as_str()) {
                    let error = json!({
                        "code": METHOD_NOT_FOUND,
                        "message": format!("Method not found: {method}"),
                    });
                    let _ = self.send(json!({"jsonrpc": "2.0", "id": id, "error": error}));
                    return;
                }
                Inbound::Request { id, method, params }
            }
            Frame::State { session_id, state } => Inbound::State { session_id, state },
            Frame::ReplayComplete { session_id } => Inbound::ReplayComplete { session_id },
        };
        let _ = inbound.send(message);
    }

    /// The answer to an `initialize` that offered ACP v2: version 2 makes
    /// this connection v2; version 1 or an error about the request is a
    /// refusal, after which the caller starts again offering 1; any other
    /// version fails the start, and any other error stays what it is.
    fn agree(&self, answer: Result<Value, RpcError>) -> Result<Value, RpcError> {
        let version = match &answer {
            Ok(result) => result.get("protocolVersion").cloned().unwrap_or_default(),
            // Sign-in (-32000) or an internal error says nothing about the version.
            Err(RpcError::Remote {
                code: -32600 | -32601 | -32602 | -32022,
                ..
            }) => {
                self.refused_v2.store(true, Ordering::Relaxed);
                return answer;
            }
            Err(_) => return answer,
        };
        let refusal = |message: String| {
            Err(RpcError::Remote {
                code: INTERNAL_ERROR,
                message,
                data: None,
            })
        };
        match version.as_u64() {
            Some(2) => {
                self.v2
                    .lock()
                    .unwrap()
                    .get_or_insert_with(Normalizer::default);
                answer
            }
            Some(1) => {
                self.refused_v2.store(true, Ordering::Relaxed);
                refusal("the agent answered an offer of ACP version 2 with version 1".into())
            }
            _ => refusal(format!(
                "the agent answered an offer of ACP version 2 with version {version}, which acp-client does not speak"
            )),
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
            v2: Mutex::new(None),
            refused_v2: AtomicBool::new(false),
            links: AtomicBool::new(false),
            fenced: Mutex::new(HashSet::new()),
            outbox: Mutex::new(Some(outbox)),
            key: Mutex::new(None),
            eof: watch::Sender::new(false),
            dropped: AtomicU64::new(0),
            inbound: inbound.downgrade(),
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
        let answer = self.send_now(method, params).await?;
        self.answered(method).await?;
        Ok(answer)
    }

    /// `request`, whose answer also puts an `Inbound::Fence` in the
    /// receiver, so a caller can tell what the agent sent before the answer
    /// from what it sent after.
    pub async fn request_fenced(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let answer = self.send_fenced(method, params).1.await?;
        self.answered(method).await?;
        Ok(answer)
    }

    /// `request_fenced`, sent before this returns, so the answer can be
    /// awaited later or never; the id is the one its `Inbound::Fence` names.
    pub fn send_fenced(
        &self,
        method: &str,
        params: Value,
    ) -> (
        u64,
        impl Future<Output = Result<Value, RpcError>> + Send + 'static,
    ) {
        self.start_request(method, params, true)
    }

    /// Sends before returning, so another request cannot overtake this one
    /// while the caller selects between the answer and other work.
    pub(crate) fn send_now(
        &self,
        method: &str,
        params: Value,
    ) -> impl Future<Output = Result<Value, RpcError>> + Send + 'static {
        self.start_request(method, params, false).1
    }

    /// After `initialize`, before anybody gets its answer: the agent's key.
    async fn answered(&self, method: &str) -> Result<(), RpcError> {
        match method {
            "initialize" => self.hand_over_key().await,
            _ => Ok(()),
        }
    }

    /// From now on the agent's `initialize` is answered once it has `key` too,
    /// so that no caller can ask it for anything before.
    pub(crate) fn hands_over(&self, key: Key) {
        *self.shared.key.lock().unwrap() = Some(key);
    }

    /// A refusal is told without the agent's words, which could repeat what
    /// they are about.
    async fn hand_over_key(&self) -> Result<(), RpcError> {
        let Some(key) = self.shared.key.lock().unwrap().take() else {
            return Ok(());
        };
        match self.send_now("authenticate", key.handed_over()).await {
            Ok(_) => Ok(()),
            Err(RpcError::Remote { code, .. }) => Err(RpcError::Remote {
                code,
                message: "The agent didn't take its key.".into(),
                data: None,
            }),
            Err(RpcError::Closed) => Err(RpcError::Closed),
        }
    }

    fn start_request(
        &self,
        method: &str,
        params: Value,
        fenced: bool,
    ) -> (
        u64,
        impl Future<Output = Result<Value, RpcError>> + Send + 'static,
    ) {
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let waiting = self.send_with_id(id, method, params, fenced);
        (id, async move {
            waiting?.await.unwrap_or(Err(RpcError::Closed))
        })
    }

    fn send_with_id(
        &self,
        id: u64,
        method: &str,
        params: Value,
        fenced: bool,
    ) -> Result<oneshot::Receiver<Result<Value, RpcError>>, RpcError> {
        if fenced {
            self.shared.fenced.lock().unwrap().insert(id);
        }
        let (answer, waiting) = oneshot::channel();
        let pending = Pending {
            answer,
            method: method.to_string(),
            session: params["sessionId"].as_str().map(str::to_string),
            offers_v2: method == "initialize" && params["protocolVersion"] == 2,
        };
        // Registered before the frame leaves, so a fast answer finds it.
        self.shared
            .pending
            .lock()
            .unwrap()
            .as_mut()
            .ok_or(RpcError::Closed)?
            .insert(id, pending);
        if let Some(v2) = self.shared.v2.lock().unwrap().as_mut() {
            v2.sent(method, &params);
        }
        let frame = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Err(error) = self.shared.send(frame) {
            if let Some(pending) = self.shared.pending.lock().unwrap().as_mut() {
                pending.remove(&id);
            }
            // The fence still comes, so a caller waiting for it reads the error now.
            let fenced = self.shared.fenced.lock().unwrap().remove(&id);
            if let Some(inbound) = self.shared.inbound.upgrade().filter(|_| fenced) {
                let _ = inbound.send(Inbound::Fence(id));
            }
            return Err(error);
        }
        Ok(waiting)
    }

    /// v2: queues the command output the normalizer's rate limit kept back
    /// once its interval has passed, after what the reader queued.
    pub fn flush(&self) {
        let Some(inbound) = self.shared.inbound.upgrade() else {
            return;
        };
        // The rate limit puts a flush an interval after the reader's last picture of that terminal.
        let mut v2 = self.shared.v2.lock().unwrap();
        let Some(v2) = v2.as_mut() else {
            return;
        };
        for frame in v2.flush(tokio::time::Instant::now()) {
            self.shared.route(frame, &inbound);
        }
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

    /// From now on a question with `mode: "url"` outside any session reaches
    /// the receiver; any other one is still answered `cancel`.
    pub fn take_links(&self) {
        self.shared.links.store(true, Ordering::Relaxed);
    }

    /// True once the agent's stdout hit EOF.
    pub fn is_closed(&self) -> bool {
        *self.shared.eof.borrow()
    }

    pub async fn closed(&self) {
        // The sender lives in `shared`, which `self` holds, so this cannot fail.
        let _ = self.shared.eof.subscribe().wait_for(|eof| *eof).await;
    }

    /// The ACP version this connection speaks: v2 once the agent took an offer of it.
    pub fn wire(&self) -> Wire {
        match self.shared.v2.lock().unwrap().is_some() {
            true => Wire::V2,
            false => Wire::V1,
        }
    }

    /// True once an offer of ACP v2 was answered with version 1 or an error.
    pub fn refused_v2(&self) -> bool {
        self.shared.refused_v2.load(Ordering::Relaxed)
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
        let _ = waiting.answer.send(Err(RpcError::Closed));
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

    // Prevents: an agent asked for anything before it has its key, and a key
    // in the words of a failure.
    #[tokio::test]
    async fn a_key_is_handed_over_before_initialize_is_answered() {
        let given = || Key::made_up("crsr_made_up");
        for refuses in [false, true] {
            let (client, _inbound, mut agent) = connect(MAX_FRAME_BYTES);
            client.hands_over(given());
            let script = async {
                let init = agent.next().await;
                assert_eq!(init["method"], "initialize");
                agent
                    .send(json!({"jsonrpc": "2.0", "id": init["id"], "result": {"protocolVersion": 1}}))
                    .await;
                let key = agent.next().await;
                assert_eq!(key["method"], "authenticate");
                assert_eq!(key["params"], given().handed_over());
                let error = json!({"code": -32602, "message": "crsr_made_up is no key"});
                let answer = match refuses {
                    false => json!({"jsonrpc": "2.0", "id": key["id"], "result": {}}),
                    true => json!({"jsonrpc": "2.0", "id": key["id"], "error": error}),
                };
                agent.send(answer).await;
            };
            let (answer, ()) = tokio::join!(client.request("initialize", json!({})), script);
            match refuses {
                false => assert_eq!(answer.unwrap(), json!({"protocolVersion": 1})),
                true => assert_eq!(
                    answer.unwrap_err().to_string(),
                    "The agent didn't take its key."
                ),
            }
        }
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

    // Prevents: an agent's own sentence shown to the person as raw JSON,
    // with `\n` where its lines break.
    #[test]
    fn an_error_whose_data_is_only_a_text_reads_as_that_text() {
        let error = |data: Value| RpcError::Remote {
            code: -32603,
            message: "Internal error".into(),
            data: Some(data),
        };
        assert_eq!(
            error(json!({"details": "No model selected.\n\nUse /login."})).to_string(),
            "Internal error: No model selected.\n\nUse /login."
        );
        assert_eq!(
            error(json!("No model selected.")).to_string(),
            "Internal error: No model selected."
        );
        // Anything more than a text, and a blank one, stay as they came.
        assert_eq!(
            error(json!({"details": "x", "reason": "y"})).to_string(),
            r#"Internal error {"details":"x","reason":"y"}"#
        );
        assert_eq!(
            error(json!({"details": " "})).to_string(),
            r#"Internal error {"details":" "}"#
        );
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
                Inbound::Fence(id) => json!(format!("fence {id}")),
                other => panic!("{other:?}"),
            });
        }
        // Only the fenced request's answer puts a fence in.
        assert_eq!(seen, [json!(1), json!("fence 1"), json!(2), json!(3)]);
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
    async fn a_link_question_without_a_session_is_cancelled_until_the_connection_takes_links() {
        let (client, mut inbound, mut agent) = connect(MAX_FRAME_BYTES);
        let link = |id: &str| {
            json!({"jsonrpc": "2.0", "id": id, "method": "elicitation/create",
                "params": {"mode": "url", "url": "https://example.com/device", "message": "m"}})
        };
        agent.send(link("e0")).await;
        assert_eq!(
            agent.next().await,
            json!({"jsonrpc": "2.0", "id": "e0", "result": {"action": "cancel"}})
        );
        client.take_links();
        agent.send(link("e1")).await;
        assert_eq!(
            inbound.recv().await,
            Some(Inbound::Request {
                id: json!("e1"),
                method: "elicitation/create".into(),
                params: link("e1")["params"].clone(),
            })
        );
        agent
            .send(json!({"jsonrpc": "2.0", "id": "e2", "method": "elicitation/create", "params": {"mode": "form"}}))
            .await;
        assert_eq!(
            agent.next().await,
            json!({"jsonrpc": "2.0", "id": "e2", "result": {"action": "cancel"}})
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

    /// Sends `initialize` offering `offered` and answers it with `answer`
    /// (a result, or `{"error": ..}`).
    async fn initialize(
        client: &RpcClient,
        agent: &mut Agent,
        offered: u64,
        answer: Value,
    ) -> Result<Value, RpcError> {
        let script = async {
            let frame = agent.next().await;
            let mut reply = json!({"jsonrpc": "2.0", "id": frame["id"]});
            match answer.get("error") {
                Some(error) => reply["error"] = error.clone(),
                None => reply["result"] = answer.clone(),
            }
            agent.send(reply).await;
        };
        let params = json!({"protocolVersion": offered});
        let (answer, ()) = tokio::join!(client.request("initialize", params), script);
        answer
    }

    fn v2_update(session: &str, update: Value) -> Value {
        json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": update}})
    }

    #[tokio::test]
    async fn an_offer_of_2_answered_2_makes_the_connection_v2() {
        let (client, mut inbound, mut agent) = connect(MAX_FRAME_BYTES);
        assert_eq!(client.wire(), Wire::V1);
        let answer = initialize(&client, &mut agent, 2, json!({"protocolVersion": 2})).await;
        assert_eq!(answer, Ok(json!({"protocolVersion": 2})));
        assert_eq!((client.wire(), client.refused_v2()), (Wire::V2, false));
        // Every frame from here goes through the normalizer.
        let state = json!({"sessionUpdate": "state_update", "state": "running", "background": []});
        agent.send(v2_update("s", state.clone())).await;
        let call = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "title": "ls", "rawOutput": null});
        agent.send(v2_update("s", call)).await;
        agent
            .send(v2_update("s", json!({"sessionUpdate": "replay_complete"})))
            .await;
        assert_eq!(
            inbound.recv().await,
            Some(Inbound::State {
                session_id: "s".into(),
                state
            })
        );
        assert_eq!(
            inbound.recv().await,
            Some(Inbound::Notification {
                method: "session/update".into(),
                params: json!({"sessionId": "s", "update": {"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "ls"}}),
            })
        );
        assert_eq!(
            inbound.recv().await,
            Some(Inbound::ReplayComplete {
                session_id: "s".into()
            })
        );
    }

    #[tokio::test]
    async fn an_offer_of_2_answered_1_or_an_error_is_a_refusal() {
        for answer in [
            json!({"protocolVersion": 1, "agentCapabilities": {}}),
            json!({"error": {"code": -32602, "message": "Invalid params"}}),
        ] {
            let (client, _inbound, mut agent) = connect(MAX_FRAME_BYTES);
            let got = initialize(&client, &mut agent, 2, answer.clone()).await;
            assert!(matches!(got, Err(RpcError::Remote { .. })), "{got:?}");
            assert_eq!((client.wire(), client.refused_v2()), (Wire::V1, true));
        }
    }

    #[tokio::test]
    async fn an_error_that_is_not_about_the_request_is_no_refusal() {
        for code in [-32000, -32603] {
            let (client, _inbound, mut agent) = connect(MAX_FRAME_BYTES);
            let error = json!({"code": code, "message": "no"});
            let got = initialize(&client, &mut agent, 2, json!({"error": error})).await;
            assert_eq!(
                got,
                Err(RpcError::Remote {
                    code,
                    message: "no".into(),
                    data: None
                })
            );
            assert_eq!((client.wire(), client.refused_v2()), (Wire::V1, false));
        }
    }

    #[tokio::test]
    async fn an_offer_of_2_answered_another_version_fails_naming_it() {
        let (client, _inbound, mut agent) = connect(MAX_FRAME_BYTES);
        let got = initialize(&client, &mut agent, 2, json!({"protocolVersion": 3})).await;
        let error = got.unwrap_err().to_string();
        assert!(error.contains("version 3"), "{error}");
        assert_eq!((client.wire(), client.refused_v2()), (Wire::V1, false));
    }

    #[tokio::test]
    async fn an_offer_of_1_stays_v1_whatever_comes_back() {
        for version in [1, 2] {
            let (client, mut inbound, mut agent) = connect(MAX_FRAME_BYTES);
            let answer = json!({"protocolVersion": version});
            let got = initialize(&client, &mut agent, 1, answer.clone()).await;
            assert_eq!(got, Ok(answer));
            assert_eq!((client.wire(), client.refused_v2()), (Wire::V1, false));
            let state = v2_update("s", json!({"sessionUpdate": "state_update"}));
            agent.send(state.clone()).await;
            assert!(matches!(
                inbound.recv().await,
                Some(Inbound::Notification { .. })
            ));
        }
    }

    #[tokio::test]
    async fn a_v2_result_is_reshaped_by_its_method_with_its_commands_before_the_fence() {
        let (client, mut inbound, mut agent) = connect(MAX_FRAME_BYTES);
        initialize(&client, &mut agent, 2, json!({"protocolVersion": 2}))
            .await
            .unwrap();
        let commands =
            json!([{"name": "review", "description": "Review", "input": null, "type": "command"}]);
        let options =
            json!([{"configId": "model", "type": "select", "currentValue": "a", "options": []}]);
        let result =
            json!({"sessionId": "s1", "configOptions": options, "availableCommands": commands});
        let script = async {
            let frame = agent.next().await;
            agent
                .send(json!({"jsonrpc": "2.0", "id": frame["id"], "result": result}))
                .await;
        };
        let (answer, ()) = tokio::join!(
            client.request_fenced("session/new", json!({"cwd": "/"})),
            script
        );
        let answer = answer.unwrap();
        assert_eq!(answer["configOptions"][0]["id"], "model");
        assert!(answer["configOptions"][0].get("configId").is_none());
        assert_eq!(
            inbound.recv().await,
            Some(Inbound::Notification {
                method: "session/update".into(),
                params: json!({"sessionId": "s1", "update": {"sessionUpdate": "available_commands_update", "availableCommands": commands}}),
            })
        );
        assert_eq!(inbound.recv().await, Some(Inbound::Fence(2)));
    }

    #[tokio::test]
    async fn a_v2_resume_with_replay_from_holds_a_status_until_its_answer() {
        let (client, mut inbound, mut agent) = connect(MAX_FRAME_BYTES);
        initialize(&client, &mut agent, 2, json!({"protocolVersion": 2}))
            .await
            .unwrap();
        let script = async {
            let frame = agent.next().await;
            assert_eq!(frame["params"]["replayFrom"], json!({"type": "start"}));
            let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
                "content": [{"type": "terminal", "terminalId": "c1"}]});
            agent.send(v2_update("s", done)).await;
            agent
                .send(json!({"jsonrpc": "2.0", "id": frame["id"], "result": {}}))
                .await;
        };
        let params = json!({"sessionId": "s", "cwd": "/", "replayFrom": {"type": "start"}});
        let (answer, ()) = tokio::join!(client.request_fenced("session/resume", params), script);
        assert_eq!(answer, Ok(json!({})));
        let mut updates = Vec::new();
        while let Some(Inbound::Notification { params, .. }) = inbound.recv().await {
            updates.push(params["update"].clone());
        }
        // Held while the replay ran, released by the resume's answer.
        assert!(updates[0].get("status").is_none(), "{updates:?}");
        assert_eq!(updates[1]["status"], "completed");
        assert_eq!(updates.len(), 2);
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

    #[tokio::test]
    async fn a_fenced_request_that_cannot_be_sent_still_gets_its_fence() {
        let (client, mut inbound, _agent) = connect(MAX_FRAME_BYTES);
        client.close_input();
        let (id, answer) = client.send_fenced("session/prompt", json!({}));
        assert_eq!(inbound.try_recv(), Ok(Inbound::Fence(id)));
        assert_eq!(answer.await, Err(RpcError::Closed));
    }
}
