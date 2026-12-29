//! One process per chat. Pi can wait for a dialog before answering even
//! the prompt, so requests, answers and events all go through one loop.

use std::collections::HashMap;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader, DuplexStream};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::time::{Instant, sleep_until};

use super::models::Models;
use super::turn::{Turn, error};
use crate::bridge::{self, Acp};
use crate::rpc::{Inbound, RpcClient};

pub(crate) fn connect<R, W>(reader: R, writer: W) -> (RpcClient, UnboundedReceiver<Inbound>)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (out, queue) = mpsc::unbounded_channel();
    let (input, events) = mpsc::unbounded_channel();
    tokio::spawn(bridge::write_lines(writer, queue));
    tokio::spawn(async move {
        bridge::read_lines(reader, bridge::MAX_LINE_BYTES, |event| {
            let _ = input.send(Value::Object(event));
        })
        .await;
    });
    bridge::connect(|worker| run(worker, out, events))
}

/// What waits for a Pi response. The value is the worker's request id.
pub(super) enum Pending {
    Initialize(Value),
    Switch(Value, String),
    State(Value, Option<String>),
    Models(Value),
    Commands(Value),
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
    pi: UnboundedSender<String>,
    sequence: u64,
    pub pending: HashMap<String, Pending>,
    pub questions: HashMap<u64, Value>,
    pub session: String,
    pub models: Models,
    v2: bool,
    switched: bool,
    pub turn: Option<Turn>,
    pub check_at: Option<Instant>,
    pub abort_at: Option<Instant>,
}

async fn run(
    worker: DuplexStream,
    pi: UnboundedSender<String>,
    mut events: UnboundedReceiver<Value>,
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
        v2: false,
        switched: false,
        turn: None,
        check_at: None,
        abort_at: None,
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
                Some(event) if event["type"] == "response" => b.response(event).await,
                Some(event) => b.event(event).await,
                None => break,
            },
            _ = sleep_until(b.check_at.unwrap_or_else(Instant::now)), if b.check_at.is_some() => {
                if !b.check() {
                    b.update(json!({"sessionUpdate": "notice", "severity": "error",
                        "title": "pi did not confirm that it was idle. The connection was closed."})).await;
                    break;
                }
            },
            _ = sleep_until(b.abort_at.unwrap_or_else(Instant::now)), if b.abort_at.is_some() => b.abort(),
        }
    }
}

impl Bridge {
    pub(super) fn send(&self, frame: Value) {
        let _ = self.pi.send(format!("{frame}\n"));
    }

    pub(super) fn number(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    pub(super) fn request(&mut self, mut frame: Value, pending: Pending) {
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
                self.v2 = params["protocolVersion"] == 2;
                self.request(json!({"type": "get_state"}), Pending::Initialize(id));
            }
            Some("session/new") => {
                if self.switched {
                    self.request(
                        json!({"type": "new_session"}),
                        Pending::Switch(id, String::new()),
                    );
                } else {
                    self.request(json!({"type": "get_state"}), Pending::State(id, None));
                }
            }
            Some("session/resume") => {
                let file = params["sessionId"].as_str().unwrap_or_default();
                if !std::path::Path::new(file).is_absolute() {
                    return self.fail(id, "This is not a pi session file.").await;
                }
                self.switched = true;
                self.request(
                    json!({"type": "switch_session", "sessionPath": file}),
                    Pending::Switch(id, file.into()),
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
            Some("session/cancel") => self.stop(),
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
            Pending::Clear => self.abort(),
            Pending::Abort => {}
            Pending::Idle => self.idle(ok, data).await,
            Pending::Commands(id) => self.opened(id, data).await,
            Pending::Initialize(id)
            | Pending::Switch(id, _)
            | Pending::State(id, _)
            | Pending::Models(id)
            | Pending::Pick(id)
            | Pending::Picked(id)
                if !ok =>
            {
                self.fail(id, why).await;
            }
            Pending::Initialize(id) => {
                let hello = if self.v2 {
                    json!({"protocolVersion": 2, "info": {"name": "pi"},
                        "capabilities": {"session": {"prompt": {"image": {}}}}})
                } else {
                    json!({"protocolVersion": 1, "agentInfo": {"name": "pi"},
                        "agentCapabilities": {"promptCapabilities": {"image": true}},
                        "authMethods": [{"id": "login", "type": "terminal", "name": "Sign in to pi",
                            "description": "Type /login in pi."}]})
                };
                self.answer(id, hello).await;
            }
            Pending::Switch(id, path) => {
                if data["cancelled"] == true {
                    return self.fail(id, "pi cancelled the change of session.").await;
                }
                self.request(
                    json!({"type": "get_state"}),
                    Pending::State(id, (!path.is_empty()).then_some(path)),
                );
            }
            Pending::State(id, expected) => {
                let file = data["sessionFile"].as_str().unwrap_or_default();
                if expected.is_some_and(|path| path != file) {
                    return self.fail(id, "pi opened another session.").await;
                }
                self.session = if self.v2 { file.into() } else { "probe".into() };
                self.models.state(data);
                self.request(json!({"type": "get_available_models"}), Pending::Models(id));
            }
            Pending::Models(id) => {
                if let Err(why) = self.models.read(data) {
                    return self.fail(id, why).await;
                }
                if self.session.is_empty() {
                    return self.fail(id, "pi did not name a session file.").await;
                }
                self.request(json!({"type": "get_commands"}), Pending::Commands(id));
            }
            // A model change also changes thinking. Ask for both again.
            Pending::Pick(id) => self.request(json!({"type": "get_state"}), Pending::Picked(id)),
            Pending::Picked(id) => {
                self.models.state(data);
                self.answer(id, json!({"configOptions": self.models.options()}))
                    .await;
            }
        }
    }

    async fn opened(&mut self, id: Value, data: &Value) {
        let mut commands =
            vec![json!({"name": "compact", "description": "Compact the conversation"})];
        for command in data["commands"].as_array().into_iter().flatten() {
            if let Some(name) = command["name"].as_str().filter(|name| *name != "compact") {
                commands.push(json!({"name": name, "description": command["description"]}));
            }
        }
        if !self.v2
            && let Some(size) = self.models.window
        {
            self.update(json!({"sessionUpdate": "usage_update", "size": size}))
                .await;
        }
        self.update(
            json!({"sessionUpdate": "available_commands_update", "availableCommands": commands}),
        )
        .await;
        self.answer(
            id,
            json!({"sessionId": self.session, "configOptions": self.models.options()}),
        )
        .await;
    }
}
