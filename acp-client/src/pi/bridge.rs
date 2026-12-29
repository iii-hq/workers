//! One process per chat. Pi can wait for a dialog before answering even
//! the prompt, so requests, answers and events all go through one loop.

use std::collections::HashMap;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader, DuplexStream};
use tokio::sync::mpsc::{Receiver, Sender, UnboundedReceiver};
use tokio::time::{Instant, sleep_until};

use super::events::error;
use super::models::Models;
use super::pipe::{self, Acp};
use super::turn::Turn;
use crate::rpc::{Inbound, RpcClient};

pub(crate) fn connect<R, W>(
    reader: R,
    writer: W,
    spec: &crate::process::SpawnSpec<'_>,
) -> (RpcClient, UnboundedReceiver<Inbound>)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (out, events) = pipe::lines(reader, writer);
    let chat = spec.session.is_some();
    let version = super::version(spec);
    pipe::connect(|worker| async move { run(worker, out, events, chat, version.await).await })
}

/// What waits for a Pi response. The value is the worker's request id.
pub(super) enum Pending {
    Initialize(Value),
    New(Value),
    State(Value, Option<String>),
    Hello(Value),
    Levels(Value, bool),
    Commands(Value),
    Local(Value, super::commands::Reply),
    Pick(Value),
    Picked(Value),
    Prompt {
        id: Value,
        first: bool,
        compact: bool,
    },
    Clear,
    Abort,
    Idle,
}

pub(super) struct Bridge {
    pub acp: Acp,
    pi: Sender<String>,
    sequence: u64,
    pub pending: HashMap<String, Pending>,
    pub questions: HashMap<u64, Value>,
    pub session: String,
    pub models: Models,
    pub chat: bool,
    pub version: Option<String>,
    resumed: bool,
    pub turn: Option<Turn>,
    pub check_at: Option<Instant>,
    pub abort_at: Option<Instant>,
    pub closed: Option<&'static str>,
}

async fn run(
    worker: DuplexStream,
    pi: Sender<String>,
    mut events: Receiver<pipe::Event>,
    chat: bool,
    version: Option<String>,
) {
    let (input, output) = tokio::io::split(worker);
    let mut lines = BufReader::new(input).lines();
    let mut b = Bridge {
        acp: Acp(output),
        pi,
        sequence: 0,
        pending: HashMap::new(),
        questions: HashMap::new(),
        session: String::new(),
        models: Models::default(),
        chat,
        version,
        resumed: false,
        turn: None,
        check_at: None,
        abort_at: None,
        closed: None,
    };
    loop {
        tokio::select! {
            line = lines.next_line() => match line {
                Ok(Some(line)) => if let Ok(frame) = serde_json::from_str(&line) {
                    b.worker(frame).await;
                },
                _ => break,
            },
            event = events.recv() => match event {
                Some(Ok(event)) if event["type"] == "response" => b.response(event).await,
                Some(Ok(event)) => b.event(event).await,
                Some(Err(reason)) => b.closed = Some(reason),
                None => break,
            },
            _ = sleep_until(b.check_at.unwrap_or_else(Instant::now)), if b.check_at.is_some() => {
                if !b.check() {
                    b.closed = Some("pi did not confirm that it was idle. The connection was closed.");
                }
            },
            _ = sleep_until(b.abort_at.unwrap_or_else(Instant::now)), if b.abort_at.is_some() => b.abort(),
        }
        if let Some(reason) = b.closed {
            b.withdraw().await;
            b.update(json!({"sessionUpdate": "notice", "severity": "error", "title": reason}))
                .await;
            break;
        }
    }
}

impl Bridge {
    pub(super) fn send(&mut self, frame: Value) {
        if self.pi.try_send(format!("{frame}\n")).is_err() {
            self.closed = Some(pipe::FULL);
        }
    }

    pub(super) fn number(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    pub(super) fn request(&mut self, mut frame: Value, pending: Pending) {
        if self.pending.len() >= pipe::MAX_LINES {
            self.closed = Some(pipe::FULL);
            return;
        }
        let id = self.number().to_string();
        frame["id"] = json!(id);
        self.pending.insert(id, pending);
        self.send(frame);
    }

    pub(super) async fn answer(&mut self, id: Value, result: Value) {
        self.acp
            .send(json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .await;
    }

    pub(super) async fn fail(&mut self, id: Value, message: &str) {
        self.acp
            .send(json!({"jsonrpc": "2.0", "id": id, "error": error(message)}))
            .await;
    }

    pub(super) async fn update(&mut self, data: Value) {
        self.acp.update(&self.session, data).await;
    }

    async fn worker(&mut self, mut frame: Value) {
        let id = frame["id"].take();
        let params = &frame["params"];
        match frame["method"].as_str() {
            None => self.choice(&id, &frame["result"]["outcome"]),
            Some("initialize") => {
                self.request(json!({"type": "get_state"}), Pending::Initialize(id));
            }
            Some("session/new") => {
                if self.resumed {
                    self.request(json!({"type": "new_session"}), Pending::New(id));
                } else {
                    self.request(json!({"type": "get_state"}), Pending::State(id, None));
                }
            }
            Some("session/resume") => {
                let session = params["sessionId"].as_str().unwrap_or_default();
                self.resumed = true;
                self.request(
                    json!({"type": "get_state"}),
                    Pending::State(id, Some(session.into())),
                );
            }
            Some("session/close") => self.answer(id, json!({})).await,
            Some(_) if params["sessionId"] != self.session || self.session.is_empty() => {
                self.fail(id, "pi has no such session open.").await;
            }
            Some("session/set_config_option") => match self.models.pick(params) {
                Some(request) => self.request(request, Pending::Pick(id)),
                None => self.fail(id, "pi does not offer this choice.").await,
            },
            Some("session/prompt") => self.prompt(id, &params["prompt"]),
            Some("session/cancel") => self.stop().await,
            Some(_) => self.fail(id, "pi does not support this request.").await,
        }
    }

    async fn response(&mut self, event: Value) {
        let Some(key) = event["id"].as_str() else {
            return;
        };
        let Some(waiting) = self.pending.remove(key) else {
            return;
        };
        let ok = event["success"] == true;
        let why = event["error"].as_str().unwrap_or("pi refused the request.");
        let data = &event["data"];
        match waiting {
            Pending::Prompt { id, first, compact } => {
                self.accepted(id, first, compact, &event).await
            }
            Pending::Clear => self.cleared(data).await,
            Pending::Abort => {}
            Pending::Idle => self.idle(ok, data).await,
            Pending::Local(id, reply) => self.local_reply(id, reply, &event).await,
            Pending::Commands(id) => self.opened(id, data).await,
            Pending::Levels(id, opening) => {
                self.models.reported_levels(data);
                if opening {
                    self.request(json!({"type": "get_commands"}), Pending::Commands(id));
                } else {
                    self.answer(id, json!({"configOptions": self.models.options()}))
                        .await;
                }
            }
            Pending::Initialize(id)
            | Pending::New(id)
            | Pending::State(id, _)
            | Pending::Hello(id)
            | Pending::Pick(id)
            | Pending::Picked(id)
                if !ok =>
            {
                self.fail(id, why).await;
            }
            Pending::Initialize(id) => self.initialize(id, data).await,
            Pending::Hello(id) => self.hello(id, data).await,
            Pending::New(id) => {
                if data["cancelled"] == true {
                    return self.fail(id, "pi cancelled the change of session.").await;
                }
                self.request(json!({"type": "get_state"}), Pending::State(id, None));
            }
            Pending::State(id, expected) => {
                let session = data["sessionId"].as_str().unwrap_or_default();
                // --session-id creates an empty session if the file is gone.
                // Let the worker open a new one with the earlier messages.
                if expected.is_some_and(|wanted| {
                    wanted != session || data["messageCount"].as_u64().unwrap_or_default() == 0
                }) {
                    return self
                        .fail(id, "pi could not reopen this conversation.")
                        .await;
                }
                if session.is_empty() {
                    return self.fail(id, "pi did not name a session.").await;
                }
                if self.models.signed_out() {
                    return self
                        .fail(id, "pi has no signed-in provider. Run pi and use /login.")
                        .await;
                }
                self.session = session.into();
                self.levels(id, data, true);
            }
            // A model change also changes thinking. Ask for both again.
            Pending::Pick(id) => self.request(json!({"type": "get_state"}), Pending::Picked(id)),
            Pending::Picked(id) => self.levels(id, data, false),
        }
    }
}
