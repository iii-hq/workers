//! One chat between the rest of the worker, which speaks ACP version 2, and
//! Codex's app server. It takes the place of the ACP adapter's process: the
//! turn, its cards, options and transcript don't know the difference.
//!
//! Everything goes through one loop, one thing at a time. While a request
//! waits for Codex, what Codex says meanwhile waits in its queue, so nothing
//! overtakes the answer it belongs to.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, DuplexStream, Lines,
    ReadHalf, WriteHalf,
};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep};
use uuid::Uuid;

use super::ask::{Ask, misleads};
use super::children::{Children, Told};
use super::commands::{self, Command};
use super::items::Items;
use super::login;
use super::models::{self, Model};
use super::modes::Modes;
use super::off::ToolsOff;
use super::peer::{Event, Peer, PeerError};
use super::picks::Picks;
use super::question::{self, Question};
use super::server::{self, OpenError};
use super::skill::{self, Enabled};
use super::stored;
use crate::elicitation;
use crate::history::{MAX_REPLAY_BYTES, REPLAY_CUT};
use crate::host::Host;
use crate::rpc::{Inbound, MAX_FRAME_BYTES, RpcClient};

/// Codex starts a thread's tools with it, and a turn may wait for a slot.
const START: Duration = Duration::from_secs(120);
const SHORT: Duration = Duration::from_secs(30);
/// For Codex's skills when one of them is off: well within the time a new
/// session has.
const SKILLS: Duration = Duration::from_secs(10);
/// How often an announced sleep is told again, so that nobody takes the
/// silence for an agent that hangs.
const STILL_ASLEEP: Duration = Duration::from_secs(60);
/// Codex may wake a little late.
const WAKES_LATE: Duration = Duration::from_secs(120);

/// What a permission card's question holds; the rest is cut.
const MAX_CARD_QUESTION: usize = 300;

const PIPE_BYTES: usize = 64 * 1024;
const STOP_TRIES: usize = 4;
const STOP_AGAIN: Duration = Duration::from_millis(50);
/// What Codex says of a steer for a turn that is over: none runs, or one it
/// started itself since.
const TURN_OVER: [&str; 2] = ["no active turn", "expected active turn id"];
/// More pages than any list has: a cursor that never ends.
const MAX_PAGES: usize = 20;
/// Threads in a page of the list.
const LIST_ROWS: u32 = 100;
/// Turns in a page of a thread's, few since one can hold many pictures.
const REPLAY_TURNS: u32 = 5;
const REPLAY_PAGE: Duration = Duration::from_secs(60);

const INTERNAL: i64 = -32603;
/// ACP's "Request cancelled": a prompt that never reached the agent.
const CANCELLED: i64 = -32800;
/// No version both sides speak: the worker then starts the agent another way.
const NO_VERSION: i64 = -32022;
const INVALID: i64 = -32602;
const NO_METHOD: i64 = -32601;
const SIGN_IN: i64 = -32000;
/// ACP's "Quota exceeded": the account's limit is used up.
const LIMIT: i64 = -32003;

/// A request of the worker's that failed.
struct Refusal {
    code: i64,
    message: String,
    data: Option<Value>,
}

fn refusal(code: i64, message: impl Into<String>) -> Refusal {
    Refusal {
        code,
        message: message.into(),
        data: None,
    }
}

/// To a message that a Stop kept back.
fn cancelled() -> Refusal {
    refusal(CANCELLED, "Request cancelled")
}

impl From<PeerError> for Refusal {
    fn from(error: PeerError) -> Self {
        match error {
            PeerError::Refused {
                code,
                message,
                data,
            } => Refusal {
                code,
                message,
                data,
            },
            error => refusal(INTERNAL, error.to_string()),
        }
    }
}

#[derive(Clone, Default)]
pub struct Options {
    /// The engine `iii` reaches from Codex's shell. That shell can be set to
    /// leave out what the process has.
    pub iii_url: Option<String>,
    /// Who knows the file of a skill in a message. Without it a skill is
    /// always sent as text.
    pub host: Option<Arc<dyn Host>>,
    /// What a person switched off for the chat.
    pub off: ToolsOff,
    /// A folder of skills Codex gets beside those it finds itself, for this
    /// process: nothing is written.
    pub more_skills: Option<PathBuf>,
}

/// An ACP client for the Codex behind `reader`, its output, and `writer`, its
/// input. The receiver ends when Codex does.
pub fn connect<R, W>(
    reader: R,
    writer: W,
    options: Options,
) -> (RpcClient, UnboundedReceiver<Inbound>)
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (peer, events) = Peer::start(reader, writer);
    serve(peer, events, options)
}

fn serve(
    peer: Peer,
    events: UnboundedReceiver<Event>,
    options: Options,
) -> (RpcClient, UnboundedReceiver<Inbound>) {
    let (ours, theirs) = tokio::io::duplex(PIPE_BYTES);
    tokio::spawn(run(peer, events, theirs, options));
    let (reader, writer) = tokio::io::split(ours);
    RpcClient::start(reader, writer, MAX_FRAME_BYTES)
}

/// Serves one connection of the worker's (`agent`) with the Codex behind
/// `peer`, until either side ends.
async fn run(peer: Peer, events: UnboundedReceiver<Event>, agent: DuplexStream, options: Options) {
    let (reader, writer) = tokio::io::split(agent);
    let mut bridge = Bridge {
        peer: peer.clone(),
        events,
        lines: BufReader::new(reader).lines(),
        kept: VecDeque::new(),
        out: writer,
        options,
        modes: Modes::read(&Value::Null, &[], &Value::Null, ""),
        models: Vec::new(),
        skills: Enabled::new(),
        off: Map::new(),
        chat: None,
        asks: HashMap::new(),
        next_ask: 1,
        says: None,
        said: 0,
        joined: None,
        unread: HashMap::new(),
        login: None,
    };
    let mut tick = interval(STILL_ASLEEP);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            line = next_line(&mut bridge.kept, &mut bridge.lines) => match line {
                Some(line) => bridge.heard(&line).await,
                // The worker is done with this Codex.
                None => break,
            },
            event = bridge.events.recv() => match event {
                Some(event) => bridge.event(event).await,
                None => break,
            },
            _ = tick.tick() => bridge.still_asleep().await,
        }
    }
    peer.close();
}

type FromWorker = Lines<BufReader<ReadHalf<DuplexStream>>>;

/// The worker's next line, those `kept` first. `None` once it is gone.
async fn next_line(kept: &mut VecDeque<String>, lines: &mut FromWorker) -> Option<String> {
    match kept.pop_front() {
        Some(line) => Some(line),
        None => lines.next_line().await.ok().flatten(),
    }
}

fn is_stop(line: &str) -> bool {
    let frame = serde_json::from_str::<Value>(line);
    frame.is_ok_and(|frame| frame["method"] == "session/cancel")
}

struct Bridge {
    peer: Peer,
    events: UnboundedReceiver<Event>,
    lines: FromWorker,
    /// Lines of the worker's read too early, while a message waited.
    kept: VecDeque<String>,
    out: WriteHalf<DuplexStream>,
    options: Options,
    modes: Modes,
    models: Vec<Model>,
    /// The skills that were on as the thread was opened, without those off.
    skills: Enabled,
    /// What is off, as settings of the thread.
    off: Map<String, Value>,
    chat: Option<Chat>,
    /// What Codex waits for, by the id of the request to the worker.
    asks: HashMap<u64, Waits>,
    next_ask: u64,
    /// What a command answered without a turn of Codex's: it goes out once
    /// the message was taken.
    says: Option<String>,
    /// How many of those there were: each is a message of its own.
    said: u64,
    /// The message Codex just took into a turn: the id it was given, and the
    /// turn's.
    joined: Option<(String, String)>,
    /// Those it has not recorded yet, by the same id: their turn, and the
    /// worker's request, which is answered once they were read.
    unread: HashMap<String, (String, Value)>,
    /// A sign-in that waits for the person: Codex's id of it, and that of the
    /// worker's request.
    login: Option<(Value, Value)>,
}

struct Waits {
    /// Codex's own id of its question.
    id: Value,
    /// The thread that asks: the chat's or a sub-agent's.
    thread: String,
    asked: Asked,
    /// While the chat's turn ran, so with a card.
    in_turn: bool,
}

/// What Codex waits for the person's word on.
enum Asked {
    /// Whether it may do something, which `auto_allow` can answer too.
    Approval(Ask),
    /// Something only the person can say.
    Question(Question),
}

impl Asked {
    /// The request to the worker, all but its session.
    fn request(&self) -> (&'static str, Value) {
        match self {
            Asked::Approval(ask) => ("session/request_permission", ask.request.clone()),
            Asked::Question(question) => (elicitation::METHOD, question.request.clone()),
        }
    }

    fn answer(&self, answer: Option<&Value>) -> Value {
        match self {
            Asked::Approval(ask) => ask.answer(answer),
            Asked::Question(question) => question.answer(answer),
        }
    }
}

/// The thread this connection opened.
struct Chat {
    thread: String,
    folder: String,
    picks: Picks,
    /// What iii tells the agent about itself; goes with the first message.
    note: Option<String>,
    /// The turn that runs, by the id its end has.
    turn: Option<String>,
    /// The same by the id that stops it: a review begins under another one
    /// (tried with 0.156.0 and 0.180.0).
    begun: Option<String>,
    /// The error of a turn that failed before it began. An older Codex gives
    /// the next one the same, which then only seems to fail (0.156.0).
    leaked: Option<Value>,
    /// Plan mode, once it was on: Codex keeps it until it is told otherwise.
    plans: Option<bool>,
    /// What the last turn started here was told to run with. Codex keeps it
    /// for a turn it starts by itself.
    told: Option<Map<String, Value>>,
    items: Items,
    /// The sleep Codex announced, by its item, and when it is over.
    sleep: Option<(String, Instant)>,
    children: Children,
    /// Stopped by the person, until their next message: a sub-agent that
    /// starts only now is stopped too.
    stopped: bool,
}

impl Bridge {
    async fn send(&mut self, frame: Value) {
        // The worker's end is gone: the loop ends with its next line.
        let _ = self.out.write_all(format!("{frame}\n").as_bytes()).await;
    }

    async fn update(&mut self, thread: &str, update: Value) {
        let params = json!({"sessionId": thread, "update": update});
        self.send(json!({"jsonrpc": "2.0", "method": "session/update", "params": params}))
            .await;
    }

    async fn updates(&mut self, updates: Vec<Value>) {
        let Some(thread) = self.chat.as_ref().map(|chat| chat.thread.clone()) else {
            return;
        };
        for update in updates {
            self.update(&thread, update).await;
        }
    }

    async fn notice(&mut self, title: &str) {
        let notice = json!({"sessionUpdate": "notice", "severity": "warning", "title": title});
        self.updates(vec![notice]).await;
    }

    async fn running(&mut self) {
        self.updates(vec![
            json!({"sessionUpdate": "state_update", "state": "running"}),
        ])
        .await;
    }

    /// A command's answer. It ends the turn it is all of, but not one it was
    /// sent into.
    async fn say(&mut self) {
        let Some(says) = self.says.take() else {
            return;
        };
        self.said += 1;
        let id = format!("command_{}", self.said);
        let said = json!({"type": "text", "text": says});
        let mut updates =
            vec![json!({"sessionUpdate": "agent_message_chunk", "messageId": id, "content": said})];
        if self.chat.as_ref().is_some_and(|chat| chat.turn.is_none()) {
            updates.push(
                json!({"sessionUpdate": "state_update", "state": "idle", "stopReason": "end_turn"}),
            );
        }
        self.updates(updates).await;
    }

    /// One line from the worker.
    async fn heard(&mut self, line: &str) {
        let Ok(Value::Object(mut frame)) = serde_json::from_str(line) else {
            return;
        };
        let params = frame.remove("params").unwrap_or(Value::Null);
        match (frame.remove("method"), frame.remove("id")) {
            (Some(Value::String(method)), Some(id)) if method == "auth/login" => {
                if let Some(answer) = self.sign_in(&id, &params).await.transpose() {
                    self.respond(id, answer).await;
                }
            }
            (Some(Value::String(method)), Some(id)) => {
                let answer = self.request(&method, &params).await;
                if let Some((mark, turn)) = self.joined.take() {
                    // Codex throws it away when the turn is stopped before it
                    // was read (tried with 0.156.0 and 0.180.0).
                    self.unread.insert(mark, (turn, id));
                    return;
                }
                let begun = method == "session/prompt" && answer.is_ok();
                let opened = matches!(method.as_str(), "session/new" | "session/resume");
                let opened = opened && answer.is_ok();
                self.respond(id, answer).await;
                if begun {
                    self.running().await;
                    self.say().await;
                }
                if opened {
                    self.updates(vec![commands::listed()]).await;
                }
            }
            (Some(Value::String(method)), None) if method == "session/cancel" => {
                self.interrupt().await;
            }
            // The person's answer to a question of Codex's.
            (None, Some(id)) => {
                let asked = id.as_u64().and_then(|id| self.asks.remove(&id));
                if let Some(waits) = asked {
                    self.answered(waits, frame.get("result")).await;
                }
            }
            _ => {}
        }
    }

    /// Hands the answer on to whoever asked in Codex.
    async fn answered(&mut self, waits: Waits, answer: Option<&Value>) {
        let chat = self.chat.as_ref();
        let goes_on = chat.is_some_and(|chat| !chat.stopped && chat.thread != waits.thread);
        let unseen = answer.is_some_and(|answer| answer["outcome"]["outcome"] == "cancelled");
        let mut told = waits.asked.answer(answer);
        if goes_on && unseen && matches!(waits.asked, Asked::Approval(_)) {
            // The chat's turn ended, not the sub-agent's: it hears a no and
            // goes on, where a cancel would stop it.
            if told["decision"] == "cancel" {
                told["decision"] = json!("decline");
            }
            if waits.in_turn {
                self.notice(
                    "The conversation's turn ended with a sub-agent's request open, so it was told no.",
                )
                .await;
            }
        }
        let _ = self.peer.answer(waits.id, told);
    }

    /// The answer to the worker's request `id`.
    async fn respond(&mut self, id: Value, answer: Result<Value, Refusal>) {
        self.send(match answer {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err(refusal) => {
                let mut error = json!({"code": refusal.code, "message": refusal.message});
                if let Some(data) = refusal.data {
                    error["data"] = data;
                }
                json!({"jsonrpc": "2.0", "id": id, "error": error})
            }
        })
        .await;
    }

    /// Signs in to ChatGPT for the worker's request `asked`: shows the link
    /// Codex gives. `None` while the person is there: `signed_in` answers.
    async fn sign_in(&mut self, asked: &Value, params: &Value) -> Result<Option<Value>, Refusal> {
        let way = login::start(&params["methodId"])
            .ok_or_else(|| refusal(INVALID, "Codex has no such way to sign in."))?;
        // A login that still works stays: Codex would replace it.
        let known = json!({"refreshToken": true});
        let works = match self.peer.request("account/read", known, SHORT).await {
            Ok(known) => known["account"]["type"] == "chatgpt",
            Err(error) => match login::unread(&error) {
                Some(unread) => unread == login::Unread::Unknown,
                None => return Err(error.into()),
            },
        };
        if works {
            return Ok(Some(json!({})));
        }
        let begun = self.peer.request("account/login/start", way, SHORT).await?;
        self.login = Some((begun["loginId"].clone(), asked.clone()));
        let id = self.next_ask;
        self.next_ask += 1;
        let link = login::link(&begun);
        self.send(
            json!({"jsonrpc": "2.0", "id": id, "method": elicitation::METHOD, "params": link}),
        )
        .await;
        Ok(None)
    }

    /// The person signed in, or it didn't work.
    async fn signed_in(&mut self, told: &Value) {
        let ours = |(login, _): &mut (Value, Value)| *login == told["loginId"];
        let Some((_, asked)) = self.login.take_if(ours) else {
            return;
        };
        let answer = match told["success"] == true {
            true => Ok(json!({})),
            false => {
                let why = told["error"].as_str().unwrap_or("Codex didn't sign in.");
                Err(refusal(INTERNAL, why))
            }
        };
        self.respond(asked, answer).await;
    }

    async fn request(&mut self, method: &str, params: &Value) -> Result<Value, Refusal> {
        match method {
            "initialize" => self.initialize(params).await,
            "auth/logout" => {
                let nothing = Value::Null;
                self.peer.request("account/logout", nothing, SHORT).await?;
                Ok(json!({}))
            }
            "session/new" => self.start(params).await,
            "session/resume" if !params["replayFrom"].is_null() => self.replay(params).await,
            "session/resume" => self.resume(params).await,
            "session/list" => self.list(params).await,
            "session/set_config_option" => self.pick(params),
            "session/prompt" => self.prompt(params).await,
            "session/close" => {
                if let Some(chat) = self.chat.take() {
                    let params = json!({"threadId": chat.thread});
                    self.peer
                        .request("thread/unsubscribe", params, SHORT)
                        .await?;
                }
                Ok(json!({}))
            }
            _ => Err(refusal(NO_METHOD, format!("Method not found: {method}"))),
        }
    }

    async fn initialize(&mut self, params: &Value) -> Result<Value, Refusal> {
        let server = server::open(&self.peer)
            .await
            .map_err(|error| match error {
                OpenError::Peer(error) => error.into(),
                // The adapter runs the turn then.
                unfit => refusal(NO_VERSION, unfit.to_string()),
            })?;
        let version = server.version.map(|version| version.to_string());
        Ok(json!({
            "protocolVersion": 2,
            "info": {"name": "codex", "title": "Codex", "version": version},
            "capabilities": {"session": {"prompt": {"image": {}}, "systemPrompt": {}}},
            "authMethods": login::ways(!params["capabilities"]["elicitation"]["url"].is_null()),
        }))
    }

    /// What is the same for a new and an old thread: the account, the modes
    /// the folder's settings allow, the models and the skills.
    async fn look_around(&mut self, cwd: &Value) -> Result<(), Refusal> {
        let ask = |method: &'static str, params: Value| {
            let peer = self.peer.clone();
            async move { peer.request(method, params, SHORT).await }
        };
        let signed_out = match ask("account/read", json!({"refreshToken": false})).await {
            Ok(account) => account["account"].is_null() && account["requiresOpenaiAuth"] == true,
            Err(error) => match login::unread(&error) {
                Some(unread) => unread == login::Unread::Broken,
                None => return Err(error.into()),
            },
        };
        if signed_out {
            return Err(refusal(SIGN_IN, "Codex is not signed in."));
        }
        let config = ask("config/read", json!({"cwd": cwd, "includeLayers": false})).await?;
        // Older ones have neither.
        let profiles = self.pages("permissionProfile/list", json!({ "cwd": cwd }));
        let profiles = profiles.await.unwrap_or_default();
        let requirements = ask("configRequirements/read", Value::Null).await;
        self.modes = Modes::read(
            &config,
            &profiles,
            &requirements.unwrap_or_default(),
            cwd.as_str().unwrap_or_default(),
        );
        self.models = models::list(&self.peer).await?;
        let folder = cwd.as_str().unwrap_or_default();
        let some_off = !self.options.off.skills.is_empty();
        let limit = if some_off { SKILLS } else { skill::LIMIT };
        let mut own = None;
        let more = self.options.more_skills.as_deref();
        if let Some(more) = more.filter(|more| more.is_dir())
            && let Some(before) = skill::listed(&self.peer, folder, limit).await
        {
            // An older Codex doesn't know it, and has its own skills alone.
            match ask("skills/extraRoots/set", json!({"extraRoots": [more]})).await {
                Ok(_) => own = Some(before),
                Err(error) => tracing::debug!(%error, "Codex takes no other folder of skills"),
            }
        }
        if some_off || own.is_some() || self.options.host.is_some() {
            self.skills = skill::enabled(&self.peer, folder, limit).await;
        }
        let doubles = own.map(|own| skill::take_doubles(&mut self.skills, &own));
        self.off = self.options.off.settings(&config, &mut self.skills);
        if let Some(doubles) = doubles.filter(|doubles| !doubles.is_empty()) {
            let rules = self.off.entry("skills.config").or_insert_with(|| json!([]));
            if let Some(rules) = rules.as_array_mut() {
                let off = doubles.into_iter();
                rules.extend(off.map(|path| json!({"path": path, "enabled": false})));
            }
        }
        Ok(())
    }

    /// How a thread is opened, new or again.
    ///
    /// The sandbox and the approvals go with each turn, so the thread itself
    /// is opened with the smallest. The features are the same in every chat.
    /// The person's own `writable_roots` can only be taken out here: Codex adds
    /// them to what a turn is told (tried with 0.156.0, 0.179.0 and 0.180.0).
    fn thread(&self, params: &Value) -> Value {
        let mut config = json!({
            "features.non_prefixed_mcp_tool_names": false,
            "features.code_mode_only_strict_3p_tools": false,
            "features.skill_mcp_dependency_install": false,
            "sandbox_workspace_write.writable_roots": [],
        });
        if let Some(url) = &self.options.iii_url {
            config["shell_environment_policy.set.III_URL"] = json!(url);
        }
        for (name, off) in &self.off {
            config[name.as_str()] = off.clone();
        }
        json!({"cwd": params["cwd"], "sandbox": "read-only", "config": config})
    }

    /// The rows of a list of Codex's, all pages of them.
    async fn pages(&self, method: &str, mut params: Value) -> Result<Vec<Value>, PeerError> {
        let mut rows = Vec::new();
        for _ in 0..MAX_PAGES {
            let page = self.peer.request(method, params.clone(), SHORT).await?;
            rows.extend(page["data"].as_array().into_iter().flatten().cloned());
            if page["nextCursor"].is_null() || page["nextCursor"] == params["cursor"] {
                break;
            }
            params["cursor"] = page["nextCursor"].clone();
        }
        Ok(rows)
    }

    async fn start(&mut self, params: &Value) -> Result<Value, Refusal> {
        self.look_around(&params["cwd"]).await?;
        let opened = self
            .peer
            .request("thread/start", self.thread(params), START)
            .await?;
        self.opened(params, &opened)
    }

    /// A page of the threads Codex has stored, the latest first. Not only of
    /// `cwd`: Codex compares it letter by letter, the worker by the real folder.
    async fn list(&self, params: &Value) -> Result<Value, Refusal> {
        let asked = json!({
            "cursor": params["cursor"],
            "limit": LIST_ROWS,
            "sortKey": "recency_at",
            "sourceKinds": stored::SOURCES,
            "modelProviders": [],
            "useStateDbOnly": true,
        });
        let page = self.peer.request("thread/list", asked, SHORT).await?;
        let rows = page["data"].as_array().into_iter().flatten();
        let rows: Vec<Value> = rows.map(stored::row).collect();
        Ok(json!({"sessions": rows, "nextCursor": page["nextCursor"]}))
    }

    /// Tells the earlier messages of a session. It is only read for that, not
    /// opened: no message can follow on this connection.
    ///
    /// The latest are read first, and no more than are kept: a thread can
    /// hold far more than that.
    async fn replay(&mut self, params: &Value) -> Result<Value, Refusal> {
        let thread = &params["sessionId"];
        let id = thread.as_str().unwrap_or_default().to_string();
        let mut asked = json!({"threadId": thread, "itemsView": "full",
            "sortDirection": "desc", "limit": REPLAY_TURNS});
        let (mut turns, mut size, mut cut) = (Vec::new(), 0, false);
        loop {
            let page = self
                .peer
                .request("thread/turns/list", asked.clone(), REPLAY_PAGE)
                .await?;
            for turn in page["data"].as_array().into_iter().flatten() {
                let updates = stored::updates(turn);
                size += json!(updates).to_string().len();
                turns.push(updates);
            }
            let next = &page["nextCursor"];
            if next.is_null() || *next == asked["cursor"] {
                break;
            }
            // Twice as much: what is kept of an update can be shorter.
            if size > 2 * MAX_REPLAY_BYTES {
                cut = true;
                break;
            }
            asked["cursor"] = next.clone();
        }
        if cut {
            self.update(&id, json!({"sessionUpdate": REPLAY_CUT})).await;
        }
        for update in turns.into_iter().rev().flatten() {
            self.update(&id, update).await;
        }
        self.update(&id, json!({"sessionUpdate": "replay_complete"}))
            .await;
        Ok(json!({"sessionId": thread}))
    }

    async fn resume(&mut self, params: &Value) -> Result<Value, Refusal> {
        self.look_around(&params["cwd"]).await?;
        let mut thread = self.thread(params);
        thread["threadId"] = params["sessionId"].clone();
        // The transcript has them already.
        thread["excludeTurns"] = json!(true);
        let peer = self.peer.clone();
        let open = || peer.request("thread/resume", thread.clone(), START);
        let opened = match open().await {
            Err(PeerError::Refused { message, .. }) if message.contains("archived") => {
                let id = json!({"threadId": params["sessionId"]});
                peer.request("thread/unarchive", id, SHORT).await?;
                open().await
            }
            opened => opened,
        };
        let opened = opened.map_err(|error| {
            let mut refusal = Refusal::from(error);
            if refusal.message.contains("active writer") {
                refusal.data = Some(json!({"reason": "thread_active_writer"}));
            }
            refusal
        })?;
        self.opened(params, &opened)
    }

    fn opened(&mut self, params: &Value, opened: &Value) -> Result<Value, Refusal> {
        let thread = opened["thread"]["id"].as_str();
        let thread =
            thread.ok_or_else(|| refusal(INTERNAL, "Codex opened a thread without an id."))?;
        let start = self.modes.start(opened);
        let picks = Picks::new(opened, &start, &self.models);
        let options = picks.options(&self.modes, &self.models);
        let note = params["systemPrompt"]["content"].as_array();
        let note = note
            .into_iter()
            .flatten()
            .filter_map(|b| b["text"].as_str());
        let note: Vec<&str> = note.collect();
        self.chat = Some(Chat {
            thread: thread.into(),
            folder: params["cwd"].as_str().unwrap_or_default().into(),
            picks,
            note: (!note.is_empty()).then(|| note.join("\n\n")),
            turn: None,
            begun: None,
            leaked: None,
            plans: (opened["collaborationMode"]["mode"] == "plan").then_some(true),
            told: None,
            items: Items::default(),
            sleep: None,
            children: Children::new(thread),
            stopped: false,
        });
        Ok(json!({"sessionId": thread, "configOptions": options}))
    }

    /// The chat a request names; one of another session is a mistake.
    fn chat(&mut self, params: &Value) -> Result<&mut Chat, Refusal> {
        let chat = self.chat.as_mut();
        chat.filter(|chat| params["sessionId"] == chat.thread.as_str())
            .ok_or_else(|| refusal(INVALID, "Codex has no such session open."))
    }

    fn pick(&mut self, params: &Value) -> Result<Value, Refusal> {
        let (modes, models) = (self.modes.clone(), self.models.clone());
        let id = params["configId"].as_str().unwrap_or_default();
        let picks = &mut self.chat(params)?.picks;
        picks
            .set(id, &params["value"], &modes, &models)
            .map_err(|error| refusal(INVALID, error))?;
        Ok(json!({"configOptions": picks.options(&modes, &models)}))
    }

    /// A message: a command, or one for Codex itself.
    async fn prompt(&mut self, params: &Value) -> Result<Value, Refusal> {
        // A Stop read while an earlier message waited counts for this one
        // too: the chat has told the person that neither went out.
        if self.kept.iter().any(|line| is_stop(line)) {
            return Err(cancelled());
        }
        let chat = self.chat(params)?;
        chat.stopped = false;
        let works = chat.turn.is_some();
        let Some(command) = commands::parse(&params["prompt"]) else {
            return self.message(params, &params["prompt"]).await;
        };
        let says = match command {
            // Codex would drop what it works on for it (tried with 0.180.0).
            Command::Compact | Command::Review(_) if works => {
                "Codex is still at work. Send this again when it is done.".to_string()
            }
            Command::Compact => {
                let peer = self.peer.clone();
                let chat = self.chat(params)?;
                let thread = json!({"threadId": chat.thread});
                // Its turn is the next to begin.
                peer.request("thread/compact/start", thread, START).await?;
                return Ok(json!({}));
            }
            Command::Review(target) => return self.review(params, target).await,
            Command::Plan(given) => {
                let peer = self.peer.clone();
                let (modes, models) = (self.modes.clone(), self.models.clone());
                let chat = self.chat(params)?;
                let on = given.is_some() || chat.plans != Some(true);
                let mut settings = Map::new();
                settings.insert("threadId".into(), json!(chat.thread));
                let mode = chat.collaboration(on, &chat.picks.turn(&modes, &models));
                settings.insert("collaborationMode".into(), mode);
                // At once, so that it holds when this process ends before the
                // next message.
                peer.request("thread/settings/update", Value::Object(settings), SHORT)
                    .await?;
                chat.plans = Some(on);
                if let Some(given) = given {
                    let mut prompt = params["prompt"].clone();
                    prompt[0]["text"] = json!(given);
                    return self.message(params, &prompt).await;
                }
                match on {
                    true => "Plan mode is on: Codex plans with you before it changes anything. Send `/plan` once more to turn it off.",
                    false => "Plan mode is off.",
                }
                .to_string()
            }
            Command::Status => {
                let (modes, models) = (self.modes.clone(), self.models.clone());
                let chat = self.chat(params)?;
                let options = chat.picks.options(&modes, &models);
                let plans = chat.plans == Some(true);
                commands::status(&options, plans, &chat.folder, &chat.thread)
            }
            Command::Skills => {
                let folders = json!({"cwds": [self.chat(params)?.folder]});
                let skills = self.peer.request("skills/list", folders, SHORT);
                commands::skills(&skills.await?, self.off.get("skills.config"))
            }
            Command::Mcp => {
                let asks = json!({"threadId": self.chat(params)?.thread,
                    "detail": "toolsAndAuthOnly"});
                commands::servers(&self.pages("mcpServerStatus/list", asks).await?)
            }
            Command::Rename(name) => {
                let named = json!({"threadId": self.chat(params)?.thread, "name": name});
                self.peer.request("thread/name/set", named, SHORT).await?;
                format!("This conversation is now called “{name}”.")
            }
            Command::Say(says) => says,
        };
        self.says = Some(says);
        Ok(json!({}))
    }

    /// Codex reviews in a turn of its own, which takes no settings along: they
    /// are told before, so that it never runs looser than the chat.
    async fn review(&mut self, params: &Value, target: Value) -> Result<Value, Refusal> {
        let peer = self.peer.clone();
        let (modes, models) = (self.modes.clone(), self.models.clone());
        let chat = self.chat(params)?;
        let picked = chat.runs_with(&modes, &models);
        let mut settings = picked.clone();
        settings.insert("threadId".into(), json!(chat.thread));
        chat.told = None;
        peer.request("thread/settings/update", Value::Object(settings), SHORT)
            .await?;
        let review = json!({"threadId": chat.thread, "target": target, "delivery": "inline"});
        let begun = peer.request("review/start", review, START).await?;
        chat.told = Some(picked);
        chat.turn = begun["turn"]["id"].as_str().map(str::to_string);
        chat.begun = None;
        Ok(json!({}))
    }

    /// Sends a message: into the turn that runs, else as a new one.
    async fn message(&mut self, params: &Value, prompt: &Value) -> Result<Value, Refusal> {
        let mut words = input(prompt, &HashMap::new());
        if self.steer(params, &words).await? {
            return Ok(json!({}));
        }
        // Only now, as Codex loads a skill at the start of a turn and never
        // in one that runs.
        let skills = skill::picked(prompt);
        let host = self.options.host.clone();
        if let Some(host) = host.filter(|_| !skills.is_empty()) {
            let items = self.items(host.as_ref(), &skills).await;
            self.catch_up().await;
            let items = items.ok_or_else(cancelled)?;
            // Codex began one by itself meanwhile, or the last one isn't over
            // after all, and it would add the message to it: again as text.
            // One it begins from here on can't be told from the message's
            // own, by its answer or its events.
            if self.chat(params)?.turn.is_some() {
                if self.steer(params, &words).await? {
                    return Ok(json!({}));
                }
            } else {
                words = input(prompt, &items);
            }
        }
        let peer = self.peer.clone();
        let (modes, models) = (self.modes.clone(), self.models.clone());
        let chat = self.chat(params)?;
        let picked = chat.runs_with(&modes, &models);
        let mut told = Map::new();
        told.insert("threadId".into(), json!(chat.thread));
        told.insert("input".into(), words);
        told.extend(picked.clone());
        told.insert("summary".into(), json!("auto"));
        if let Some(note) = &chat.note {
            let note = json!({"iii": {"value": note, "kind": "application"}});
            told.insert("additionalContext".into(), note);
        }
        // Until it is answered nobody knows what Codex runs with.
        chat.told = None;
        let begun = peer
            .request("turn/start", Value::Object(told), START)
            .await?;
        chat.told = Some(picked);
        chat.note = None;
        chat.turn = begun["turn"]["id"].as_str().map(str::to_string);
        Ok(json!({}))
    }

    /// Sends a message into the turn that runs. `false` when none runs any
    /// more, and the message needs one of its own.
    ///
    /// `chat.turn` stays until another one has begun: when none does, its
    /// end is still to be told.
    async fn steer(&mut self, params: &Value, input: &Value) -> Result<bool, Refusal> {
        let peer = self.peer.clone();
        let (modes, models) = (self.modes.clone(), self.models.clone());
        let chat = self.chat(params)?;
        let Some(turn) = &chat.turn else {
            return Ok(false);
        };
        if chat.told.as_ref() != Some(&chat.runs_with(&modes, &models)) {
            // One Codex started by itself, with what an earlier message was
            // told: a mode picked since counts from this message on.
            stop(&peer, &chat.thread, chat.begun.as_ref().unwrap_or(turn)).await?;
            return Ok(false);
        }
        let mark = Uuid::new_v4().to_string();
        let told = json!({"threadId": chat.thread, "input": input, "expectedTurnId": turn,
            "clientUserMessageId": mark});
        match peer.request("turn/steer", told, SHORT).await {
            // It ended a moment before, which this bridge has yet to hear.
            Err(PeerError::Refused { message, .. })
                if TURN_OVER.iter().any(|over| message.contains(over)) =>
            {
                Ok(false)
            }
            // Codex may read it all the same: its record or the turn's end tells.
            Err(PeerError::Unanswered { .. }) | Ok(_) => {
                self.joined = Some((mark, turn.clone()));
                Ok(true)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// The `skills` of a message that Codex loads itself. `None` when a Stop
    /// comes meanwhile: the message must not start a turn after it.
    async fn items(
        &mut self,
        host: &dyn Host,
        skills: &[skill::Picked<'_>],
    ) -> Option<HashMap<usize, Value>> {
        let folder = self.chat.as_ref()?.folder.as_str();
        let mut items = pin!(skill::items(host, &self.peer, folder, &self.skills, skills));
        loop {
            tokio::select! {
                biased;
                line = self.lines.next_line() => {
                    // Without one the worker is gone, which the loop sees too.
                    let line = line.ok().flatten()?;
                    let stop = is_stop(&line);
                    // Its turn comes after this message's, a Stop's too: Codex
                    // may have a turn of its own.
                    self.kept.push_back(line);
                    if stop {
                        return None;
                    }
                }
                items = &mut items => return Some(items),
            }
        }
    }

    /// Hears what Codex has said so far. Only while no request waits for its
    /// answer, so that nothing overtakes one.
    async fn catch_up(&mut self) {
        for _ in 0..self.events.len() {
            let Ok(event) = self.events.try_recv() else {
                break;
            };
            self.event(event).await;
        }
    }

    /// Stop: ends the turn, each sub-agent's, and every command they left
    /// running.
    async fn interrupt(&mut self) {
        let Some(chat) = &mut self.chat else {
            return;
        };
        chat.stopped = true;
        // The chat's first, so that it starts no other meanwhile.
        let turn = chat
            .turn
            .as_ref()
            .map(|turn| chat.begun.as_ref().unwrap_or(turn));
        let own = (chat.thread.clone(), turn.cloned());
        for (thread, turn) in std::iter::once(own).chain(chat.children.threads()) {
            halt(&self.peer, &thread, turn.as_deref()).await;
        }
    }

    async fn event(&mut self, event: Event) {
        match event {
            Event::Notification { method, params } => {
                // By its id, whoever asked.
                if method == "serverRequest/resolved" {
                    self.taken_back(&params["requestId"]).await;
                    return;
                }
                let own = self.is_own(&params);
                if let Some(chat) = &mut self.chat {
                    let thread = params["threadId"].as_str().unwrap_or(&chat.thread);
                    let told: Told = match own {
                        true => chat.children.named(thread, &method, &params["item"]),
                        false => chat.children.event(thread, &method, &params),
                    };
                    let names = own && !told.is_empty();
                    self.pass_on(told).await;
                    if names {
                        self.halt_late().await;
                    }
                }
                let thread = params["threadId"].as_str().unwrap_or_default();
                match method.as_str() {
                    _ if own => self.told(&method, &params).await,
                    "turn/started" => self.halt_late().await,
                    "turn/completed" => self.withdraw_of(thread).await,
                    _ => {}
                }
            }
            Event::Request { id, method, params } => self.asked(id, &method, &params).await,
        }
    }

    /// Updates of the chat's and of its sub-agents'.
    async fn pass_on(&mut self, told: Told) {
        for (session, update) in told {
            self.update(&session, update).await;
        }
    }

    /// A sub-agent that began to work after a Stop is stopped too.
    async fn halt_late(&mut self) {
        let chat = self.chat.as_ref().filter(|chat| chat.stopped);
        let threads = chat.map(|chat| chat.children.threads());
        for (thread, turn) in threads.unwrap_or_default() {
            if turn.is_some() {
                halt(&self.peer, &thread, turn.as_deref()).await;
            }
        }
    }

    /// About this chat's thread, or about none; a sub-agent has its own.
    fn is_own(&self, params: &Value) -> bool {
        match (params["threadId"].as_str(), &self.chat) {
            (Some(thread), Some(chat)) => thread == chat.thread,
            (thread, _) => thread.is_none(),
        }
    }

    async fn told(&mut self, method: &str, params: &Value) {
        match method {
            "turn/started" => {
                let id = params["turn"]["id"].as_str().map(str::to_string);
                let Some(chat) = self.chat.as_mut() else {
                    return;
                };
                chat.items.event(method, params);
                chat.begun = id.clone();
                if chat.turn.is_none() {
                    chat.turn = id.clone();
                }
                // A command's turn is known only now: Stop may have come first.
                if chat.stopped {
                    let thread = chat.thread.clone();
                    halt(&self.peer, &thread, id.as_deref()).await;
                }
                self.running().await;
            }
            "thread/name/updated" => {
                let name = &params["threadName"];
                self.updates(vec![
                    json!({"sessionUpdate": "session_info_update", "title": name}),
                ])
                .await;
            }
            "turn/completed" => self.ended(&params["turn"]).await,
            "error" => self.failed(params).await,
            "account/login/completed" => self.signed_in(params).await,
            _ => {
                let Some(chat) = self.chat.as_mut() else {
                    return;
                };
                chat.note_sleep(method, &params["item"]);
                let updates = chat.items.event(method, params);
                self.updates(updates).await;
                let mark = params["item"]["clientId"].as_str();
                if let Some((_, id)) = mark.and_then(|mark| self.unread.remove(mark)) {
                    self.respond(id, Ok(json!({}))).await;
                }
            }
        }
    }

    /// A turn can fail before it begins, as a review of a branch does where
    /// there is no Git repository. Codex tells of no end then.
    async fn failed(&mut self, params: &Value) {
        let Some(chat) = self.chat.as_mut() else {
            return;
        };
        chat.leaked = None;
        let turn = &params["turnId"];
        let is_over = params["willRetry"] != true && chat.begun.is_none();
        if is_over && chat.turn.is_some() && chat.turn.as_deref() == turn.as_str() {
            let error = &params["error"];
            self.ended(&json!({"id": turn, "status": "failed", "error": error}))
                .await;
            if let Some(chat) = self.chat.as_mut() {
                chat.leaked = Some(error["message"].clone());
            }
        }
    }

    async fn ended(&mut self, turn: &Value) {
        // Before the idle state, which ends the turn for the worker.
        let ended = turn["id"].as_str().unwrap_or_default();
        let unread = self.unread.extract_if(|_, (turn, _)| turn == ended);
        for (_, (_, id)) in unread.collect::<Vec<_>>() {
            let code = match turn["status"] == "interrupted" {
                true => CANCELLED,
                false => INTERNAL,
            };
            let lost = "The turn ended before Codex read the message.";
            self.respond(id, Err(refusal(code, lost))).await;
        }
        let Some(chat) = self.chat.as_mut() else {
            return;
        };
        if chat.turn.as_deref() != turn["id"].as_str() {
            return;
        }
        let mut turn = turn.clone();
        let leaked = chat.leaked.take();
        if turn["status"] == "failed" && leaked.is_some_and(|m| m == turn["error"]["message"]) {
            turn["status"] = json!("completed");
        }
        chat.turn = None;
        chat.begun = None;
        chat.sleep = None;
        let cut = turn["status"] != "completed";
        let mut updates = chat.items.finish(cut);
        let mut state = end_of(&turn);
        state["sessionUpdate"] = json!("state_update");
        state["state"] = json!("idle");
        updates.push(state);
        let thread = chat.thread.clone();
        self.withdraw_of(&thread).await;
        self.updates(updates).await;
    }

    /// Codex asks something, and its turn stands still until it is answered.
    async fn asked(&mut self, id: Value, method: &str, params: &Value) {
        let own = self.is_own(params);
        let ask = self.chat.as_ref().and_then(|chat| {
            let thread = params["threadId"].as_str().filter(|_| !own);
            // One nobody named may be anybody's.
            let (thread, items) = match thread {
                Some(thread) => (thread, chat.children.items(thread)?),
                None => (chat.thread.as_str(), &chat.items),
            };
            let call = params["itemId"].as_str().and_then(|id| items.call(id));
            let ask = Ask::new(method, params, call, &chat.folder).map(Asked::Approval);
            let ask = ask.or_else(|| {
                let calls = |server: &str, given: &Value| items.calls(server, given);
                Question::new(method, params, calls).map(Asked::Question)
            })?;
            Some((thread.to_string(), ask))
        });
        let Some((thread, ask)) = ask else {
            match no(method) {
                Some(answer) => {
                    let _ = self.peer.answer(id, answer);
                }
                None => {
                    let _ = self.peer.refuse(id, method);
                }
            }
            let server = params["serverName"].as_str().filter(|_| own);
            let who = match server {
                Some(server) => format!("The MCP server {server}"),
                None if own => "Codex".into(),
                None => "A sub-agent of Codex's".into(),
            };
            let what = match question::is_secret(method, params) {
                true => "something secret, which a card would keep in the chat",
                false => "something the chat can't show",
            };
            let told = match method == question::OWN {
                true => "it got no answer",
                false => "it was told no",
            };
            self.notice(&format!("{who} asked for {what}, so {told}."))
                .await;
            return;
        };
        let (asks, mut request) = ask.request();
        request["sessionId"] = json!(thread);
        let who = self.chat.as_ref().filter(|_| !own);
        if let Some(who) = who.and_then(|chat| chat.children.name(&thread)) {
            by(who, &mut request);
        }
        let number = self.next_ask;
        self.next_ask += 1;
        let waits = Waits {
            id,
            thread,
            asked: ask,
            in_turn: self.chat.as_ref().is_some_and(|chat| chat.turn.is_some()),
        };
        self.asks.insert(number, waits);
        self.send(json!({"jsonrpc": "2.0", "id": number,
            "method": asks, "params": request}))
            .await;
    }

    /// The turn of `thread` is over, so it waits for no answer any more. What
    /// another one asked stays: a sub-agent can work on after the chat's turn.
    async fn withdraw_of(&mut self, thread: &str) {
        let asks = self.asks.iter().filter(|(_, waits)| waits.thread == thread);
        let numbers: Vec<u64> = asks.map(|(number, _)| *number).collect();
        for number in numbers {
            self.withdraw(number).await;
        }
    }

    /// Codex no longer waits for its question `id`: answered, or gone.
    async fn taken_back(&mut self, id: &Value) {
        let mut asks = self.asks.iter();
        let asked = asks.find(|(_, waits)| waits.id == *id);
        if let Some(number) = asked.map(|(number, _)| *number) {
            self.withdraw(number).await;
        }
    }

    async fn withdraw(&mut self, number: u64) {
        self.asks.remove(&number);
        self.send(json!({"jsonrpc": "2.0", "method": "$/cancel_request",
            "params": {"requestId": number}}))
            .await;
    }

    async fn still_asleep(&mut self) {
        let chat = self.chat.as_ref();
        let asleep = chat.and_then(|chat| chat.sleep.as_ref());
        if asleep.is_some_and(|(_, until)| Instant::now() < *until) {
            self.running().await;
        }
    }
}

impl Chat {
    /// What Codex is told to run with.
    fn runs_with(&self, modes: &Modes, models: &[Model]) -> Map<String, Value> {
        let mut told = self.picks.turn(modes, models);
        if let Some(plans) = self.plans {
            let mode = self.collaboration(plans, &told);
            told.insert("collaborationMode".into(), mode);
        }
        told
    }

    /// Plan mode on or off, with the model and the effort of `picked`.
    fn collaboration(&self, plans: bool, picked: &Map<String, Value>) -> Value {
        let settings = json!({
            "model": picked.get("model"),
            "reasoning_effort": picked.get("effort"),
            "developer_instructions": null,
        });
        json!({"mode": if plans { "plan" } else { "default" }, "settings": settings})
    }

    fn note_sleep(&mut self, method: &str, item: &Value) {
        let id = item["id"].as_str().unwrap_or_default();
        match method {
            "item/started" if item["type"] == "sleep" => {
                let lasts = Duration::from_millis(item["durationMs"].as_u64().unwrap_or_default());
                let until = Instant::now().checked_add(lasts.saturating_add(WAKES_LATE));
                self.sleep = until.map(|until| (id.to_string(), until));
            }
            "item/completed" if self.sleep.as_ref().is_some_and(|(asleep, _)| asleep == id) => {
                self.sleep = None;
            }
            _ => {}
        }
    }
}

/// Says on a card which sub-agent asks.
fn by(who: &str, request: &mut Value) {
    let nameless = "A sub-agent".to_string();
    let named = match misleads(who) {
        true => nameless.clone(),
        false => format!("Sub-agent “{who}”"),
    };
    let Some(title) = request["title"].as_str() else {
        if request["message"] == "" {
            request["message"] = json!(format!("{named} asks."));
        }
        return;
    };
    // An approval's question is its title and its call's, in so much room.
    let call = request["subject"]["toolCall"]["title"].as_str();
    let call = call.unwrap_or_default().chars().count();
    let titled = format!("{named}: {title}");
    let titled = match titled.chars().count() + 1 + call > MAX_CARD_QUESTION {
        true => format!("{nameless}: {title}"),
        false => titled,
    };
    request["title"] = json!(titled);
}

/// Ends the turn that runs, and the commands this one and earlier ones left
/// running.
async fn halt(peer: &Peer, thread: &str, turn: Option<&str>) {
    let stopped = match turn {
        Some(turn) => stop(peer, thread, turn).await,
        None => Ok(()),
    };
    let clean = json!({"threadId": thread});
    let cleaned = peer.request("thread/backgroundTerminals/clean", clean, SHORT);
    // The worker ends its process then.
    if let Err(error) = stopped.and(cleaned.await.map(drop)) {
        tracing::debug!(%error, "Codex did not take the stop");
    }
}

/// Interrupts the turn. Codex refuses that for a moment after it answered the
/// start (tried with 0.179.0), just as for a turn that ended, so it is asked
/// again a few times; refused to the end, that turn is over.
async fn stop(peer: &Peer, thread: &str, turn: &str) -> Result<(), PeerError> {
    for _ in 0..STOP_TRIES {
        let params = json!({"threadId": thread, "turnId": turn});
        match peer.request("turn/interrupt", params, SHORT).await {
            Ok(_) => return Ok(()),
            Err(PeerError::Refused { .. }) => sleep(STOP_AGAIN).await,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// A message's blocks as Codex takes them, those of `skills` as the item
/// there, by their place.
fn input(prompt: &Value, skills: &HashMap<usize, Value>) -> Value {
    let blocks = prompt.as_array().into_iter().flatten().enumerate();
    let input: Vec<Value> = blocks
        .filter_map(|(at, block)| match block["type"].as_str()? {
            _ if skills.contains_key(&at) => skills.get(&at).cloned(),
            "text" => Some(json!({"type": "text", "text": block["text"], "text_elements": []})),
            "image" => {
                let (mime, data) = (block["mimeType"].as_str()?, block["data"].as_str()?);
                Some(json!({"type": "image", "url": format!("data:{mime};base64,{data}")}))
            }
            _ => None,
        })
        .collect();
    json!(input)
}

/// A no to a question this worker can't show; `None` for one that has no
/// such answer.
fn no(method: &str) -> Option<Value> {
    match method {
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            Some(json!({"decision": "decline"}))
        }
        "item/permissions/requestApproval" => Some(json!({"permissions": {}, "scope": "turn"})),
        _ => question::unshown(method),
    }
}

/// How a turn ended, as ACP's `stopReason` and `error`.
pub(super) fn end_of(turn: &Value) -> Value {
    let reason = match turn["status"].as_str() {
        Some("completed") => "end_turn",
        Some("interrupted") => "cancelled",
        _ => return json!({"stopReason": "error", "error": error(&turn["error"])}),
    };
    json!({ "stopReason": reason })
}

/// Why a turn failed, in Codex's words.
fn error(error: &Value) -> Value {
    let said = error["message"].as_str().filter(|said| !said.is_empty());
    let said = said.unwrap_or("Codex ended this turn without saying why.");
    let code = match error["codexErrorInfo"].as_str() {
        Some("unauthorized") => SIGN_IN,
        Some("usageLimitExceeded") => LIMIT,
        _ => INTERNAL,
    };
    let message = match error["additionalDetails"].as_str() {
        // A limit's sentence ends with the time it resets, for who reads that.
        Some(more) if code != LIMIT && !more.is_empty() && more != said => {
            format!("{said} {more}")
        }
        _ => said.to_string(),
    };
    json!({"code": code, "message": message})
}

#[cfg(test)]
mod tests {
    use super::super::items::tests::turn;
    use super::super::peer::MAX_LINE_BYTES;
    use super::super::peer::tests::{Fake, SOON, connect};
    use super::super::skill::tests::{Directory, as_item, block, listed, write};
    use super::*;
    use crate::rpc::RpcError;
    use crate::wire::{self, End, TurnTracker, Wire};

    const THREAD: &str = "01a2ac09-800a-79b1-91ba-1b451c3253d9";

    /// The worker's end of a chat, and Codex's.
    struct Lab {
        rpc: RpcClient,
        inbound: UnboundedReceiver<Inbound>,
        codex: Fake,
    }

    impl Lab {
        fn new() -> Lab {
            Lab::with(None)
        }

        fn with(host: Option<Arc<dyn Host>>) -> Lab {
            Lab::set(|options| options.host = host)
        }

        fn set(set: impl FnOnce(&mut Options)) -> Lab {
            let (peer, events, codex) = connect(MAX_LINE_BYTES);
            let mut options = Options {
                iii_url: Some("ws://localhost:49134".into()),
                ..Options::default()
            };
            set(&mut options);
            let (rpc, inbound) = serve(peer, events, options);
            Lab {
                rpc,
                inbound,
                codex,
            }
        }

        /// Codex's side of each request in `script`, by its method; gives
        /// their params.
        async fn answers(codex: &mut Fake, script: &[(&str, Value)]) -> Vec<Value> {
            let mut params = Vec::new();
            for (method, answer) in script {
                let asked = codex.next().await;
                assert_eq!(asked["method"], *method, "{asked}");
                params.push(asked["params"].clone());
                let mut frame = json!({"id": asked["id"]});
                match answer.get("error") {
                    Some(error) => frame["error"] = error.clone(),
                    None => frame["result"] = answer.clone(),
                }
                codex.send(frame).await;
            }
            params
        }

        /// A notification of Codex's about `thread`.
        async fn tell(&mut self, method: &str, thread: &str, mut params: Value) {
            params["threadId"] = json!(thread);
            let told = json!({"method": method, "params": params});
            self.codex.send(told).await;
        }

        /// Asks the bridge `method` while Codex answers by `script`.
        async fn ask(
            &mut self,
            method: &str,
            params: Value,
            script: &[(&str, Value)],
        ) -> (Result<Value, RpcError>, Vec<Value>) {
            let asked = async {
                let answer = tokio::time::timeout(SOON, self.rpc.request(method, params));
                answer.await.expect("an answer in time")
            };
            tokio::join!(asked, Lab::answers(&mut self.codex, script))
        }

        /// A chat with its thread open, and what `thread/start` was told.
        async fn open() -> (Lab, Value) {
            Lab::open_on(Lab::new(), None).await
        }

        /// A chat of a person with these skills, as iii has them and as Codex
        /// lists them when the thread is opened.
        async fn with_skills(iii: Directory, codex: Value) -> Lab {
            let lab = Lab::with(Some(Arc::new(iii)));
            Lab::open_on(lab, Some(codex)).await.0
        }

        async fn open_on(mut lab: Lab, skills: Option<Value>) -> (Lab, Value) {
            let agent = json!({"userAgent": "iii/0.179.0 (Linux)"});
            let hello = wire::initialize_params(Wire::V2);
            let (hello, _) = lab.ask("initialize", hello, &[("initialize", agent)]).await;
            assert_eq!(hello.unwrap()["info"]["version"], "0.179.0");
            assert_eq!(lab.codex.next().await["method"], "initialized");
            let new = json!({"cwd": "/work/project", "mcpServers": [], "systemPrompt":
                {"mode": "append", "content": [{"type": "text", "text": "About iii"}]}});
            let mut script = around(Value::Null);
            script.extend(skills.map(|skills| ("skills/list", skills)));
            script.push(("thread/start", opened()));
            let (session, mut told) = lab.ask("session/new", new, &script).await;
            assert_eq!(session.unwrap()["sessionId"], THREAD);
            let Inbound::Notification { params, .. } = lab.next().await else {
                panic!("the `/` menu gets its list");
            };
            let listed = &params["update"]["availableCommands"];
            assert!(listed.to_string().contains("\"compact\""));
            (lab, told.pop().unwrap())
        }

        async fn prompt(
            &mut self,
            words: &str,
            script: &[(&str, Value)],
        ) -> (Result<Value, RpcError>, Vec<Value>) {
            self.ask("session/prompt", message(&[words]), script).await
        }

        /// Sends a message into the turn that runs; `then` is what Codex tells
        /// after it took it, from the id the message was given.
        async fn steer(
            &mut self,
            params: Value,
            then: impl Fn(&str) -> Value,
        ) -> (Result<Value, RpcError>, Value) {
            let answer = tokio::time::timeout(SOON, self.rpc.request("session/prompt", params));
            let codex = &mut self.codex;
            let codexs = async {
                let mut told = Lab::answers(codex, &[("turn/steer", json!({}))]).await;
                let told = told.pop().unwrap();
                let mark = told["clientUserMessageId"].as_str().unwrap();
                codex.send(then(mark)).await;
                told
            };
            let (answer, told) = tokio::join!(answer, codexs);
            (answer.expect("an answer in time"), told)
        }

        async fn next(&mut self) -> Inbound {
            let next = tokio::time::timeout(SOON, self.inbound.recv()).await;
            next.expect("a message in time").expect("a message")
        }

        /// Everything up to the state that ends the turn, and that state.
        async fn until_idle(&mut self) -> (Vec<Inbound>, Value) {
            let mut seen = Vec::new();
            loop {
                match self.next().await {
                    Inbound::State { state, .. } if state["state"] == "idle" => {
                        return (seen, state);
                    }
                    message => seen.push(message),
                }
            }
        }

        /// The recorded turn `part`, as Codex tells it now.
        async fn play(&mut self, part: &str) {
            for line in turn(part) {
                self.codex.send(line).await;
            }
        }
    }

    /// The params of a message with these text blocks.
    fn message(texts: &[&str]) -> Value {
        let blocks = texts
            .iter()
            .map(|text| json!({"type": "text", "text": text}));
        json!({"sessionId": THREAD, "prompt": blocks.collect::<Vec<_>>()})
    }

    /// `text` as Codex is told it.
    fn as_text(text: &str) -> Value {
        json!({"type": "text", "text": text, "text_elements": []})
    }

    /// What is asked before a thread is opened.
    fn around(account: Value) -> Vec<(&'static str, Value)> {
        let account = match account.is_null() {
            true => json!({"account": {"type": "chatgpt"}, "requiresOpenaiAuth": true}),
            false => account,
        };
        vec![
            ("account/read", account),
            ("config/read", json!({"config": {}})),
            ("permissionProfile/list", json!({"data": []})),
            ("configRequirements/read", json!({"requirements": null})),
            (
                "model/list",
                json!({"data": [{"id": "big", "model": "big", "displayName": "GPT-Big",
                "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "ultra"}],
                "defaultReasoningEffort": "low"}]}),
            ),
        ]
    }

    fn opened() -> Value {
        json!({"thread": {"id": THREAD}, "model": "big", "reasoningEffort": "low", "serviceTier": null})
    }

    fn begun(part: &str) -> Value {
        let events = turn(part);
        let started = events.iter().find(|line| line["method"] == "turn/started");
        json!({"turn": started.unwrap()["params"]["turn"]})
    }

    /// Codex recorded the message it was given with the id `mark`.
    fn recorded_as(mark: &str) -> Value {
        let item = json!({"type": "userMessage", "id": "u", "clientId": mark, "content": []});
        json!({"method": "item/started", "params": {"threadId": THREAD, "item": item}})
    }

    fn updates(seen: &[Inbound]) -> Vec<Value> {
        let updates = seen.iter().filter_map(|message| match message {
            Inbound::Notification { method, params } if method == "session/update" => {
                assert_eq!(params["sessionId"], THREAD);
                Some(params["update"].clone())
            }
            _ => None,
        });
        updates.collect()
    }

    /// An old thread of a project marked as untrusted keeps the person's
    /// approval policy.
    #[tokio::test]
    async fn an_untrusted_project_stays_so_in_an_old_thread() {
        let root = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(root.path()).unwrap();
        let folder = |path: &str| {
            std::fs::create_dir_all(root.join(path)).unwrap();
            root.join(path)
        };
        for (record, tree) in [
            ("main/.git/worktrees/tree", "tree/deep"),
            ("bare/.bare/worktrees/own", "bare/own/deep"),
        ] {
            let link = format!("gitdir: {}\n", folder(record).display());
            let top = folder(tree).parent().unwrap().join(".git");
            std::fs::write(top, link).unwrap();
        }
        let mut projects = json!({});
        for (path, level) in [
            ("main", "untrusted"),
            ("main/open", "trusted"),
            ("tree", "trusted"),
            ("bare", "untrusted"),
        ] {
            projects[folder(path).to_str().unwrap()] = json!({"trust_level": level});
        }
        for (path, policy) in [
            ("main/deep", "untrusted"),
            ("main/open", "on-request"),
            // Its top is trusted, the project it is a worktree of is not.
            ("tree/deep", "untrusted"),
            ("tree", "on-request"),
            ("bare/own/deep", "untrusted"),
            ("elsewhere", "on-request"),
        ] {
            let (mut lab, _) = Lab::open().await;
            let mut script = around(Value::Null);
            script[1].1 = json!({"config": {"projects": projects}});
            let mut thread = opened();
            thread["approvalPolicy"] = json!("on-request");
            thread["approvalsReviewer"] = json!("auto_review");
            script.push(("thread/resume", thread));
            let resume = json!({"sessionId": THREAD, "cwd": folder(path)});
            lab.ask("session/resume", resume, &script).await.0.unwrap();
            let begun = json!({"turn": {"id": "a", "status": "inProgress"}});
            let (_, told) = lab.prompt("go", &[("turn/start", begun)]).await;
            assert_eq!(told[0]["approvalPolicy"], policy, "{path}");
        }
    }

    #[tokio::test]
    async fn a_thread_is_opened_the_same_way_in_every_chat() {
        let (_lab, told) = Lab::open().await;
        assert_eq!(told["sandbox"], "read-only");
        assert_eq!(told["cwd"], "/work/project");
        let switches = told["config"].as_object().unwrap();
        let off = switches.iter().filter(|(_, on)| **on == false);
        assert_eq!(off.count(), 3);
        let url = "shell_environment_policy.set.III_URL";
        assert_eq!(switches[url], "ws://localhost:49134");
        // Codex would add the person's to every turn.
        let roots = "sandbox_workspace_write.writable_roots";
        assert_eq!(switches[roots], json!([]));
    }

    #[tokio::test]
    async fn a_message_runs_a_turn_with_the_chats_picks_and_ends_at_its_end() {
        let (mut lab, _) = Lab::open().await;
        let pick = json!({"sessionId": THREAD, "configId": "mode", "value": "workspace-write", "type": "id"});
        let (options, _) = lab.ask("session/set_config_option", pick, &[]).await;
        // In version 1's words, as the rest of the worker reads them.
        assert_eq!(
            options.unwrap()["configOptions"][0]["currentValue"],
            "workspace-write"
        );

        let part = "a command";
        let (taken, told) = lab.prompt("go", &[("turn/start", begun(part))]).await;
        taken.unwrap();
        let told = &told[0];
        assert_eq!(told["input"][0]["text"], "go");
        assert_eq!(told["model"], "big");
        assert_eq!(told["effort"], "low");
        assert_eq!(told["approvalsReviewer"], "user");
        assert_eq!(told["sandboxPolicy"]["type"], "workspaceWrite");
        assert_eq!(told["additionalContext"]["iii"]["value"], "About iii");
        lab.play(part).await;
        let (seen, idle) = lab.until_idle().await;
        assert_eq!(idle["stopReason"], "end_turn");
        let seen = updates(&seen);
        let result = seen
            .iter()
            .rfind(|u| u["sessionUpdate"] == "tool_call_update")
            .unwrap();
        assert_eq!(result["status"], "completed");
        assert_eq!(result["content"][0]["content"]["text"], "one\ntwo\n");
        // The person's message, so that the answer goes below it.
        let taken_in = |u: &&Value| u["sessionUpdate"] == "user_message_chunk";
        assert_eq!(seen.iter().filter(taken_in).count(), 1);
        let said = seen
            .iter()
            .filter(|u| u["sessionUpdate"] == "agent_message_chunk");
        let said: String = said.filter_map(|u| u["content"]["text"].as_str()).collect();
        assert_eq!(said, "done");

        // Told once: Codex keeps it.
        let part = "think and say";
        let (_, told) = lab.prompt("more", &[("turn/start", begun(part))]).await;
        assert!(told[0].get("additionalContext").is_none());
    }

    #[tokio::test]
    async fn the_turns_end_is_told_as_the_tracker_reads_it() {
        let (mut lab, _) = Lab::open().await;
        let mut tracker = TurnTracker::new(THREAD);
        tracker.sent();
        let part = "a command";
        let (taken, _) = lab.prompt("go", &[("turn/start", begun(part))]).await;
        assert_eq!(tracker.answered(true, taken.is_ok()), None);
        lab.play(part).await;
        let end = loop {
            if let Inbound::State { session_id, state } = lab.next().await
                && let Some(end) = tracker.state(&session_id, &state)
            {
                break end;
            }
        };
        assert!(matches!(end, End::Idle(state) if state["stopReason"] == "end_turn"));
    }

    #[tokio::test]
    async fn a_question_waits_for_the_person_and_their_answer_reaches_codex() {
        let (mut lab, _) = Lab::open().await;
        let part = "a file that asks";
        lab.prompt("go", &[("turn/start", begun(part))])
            .await
            .0
            .unwrap();
        let mut rest = turn(part);
        let at = rest
            .iter()
            .position(|line| line["method"] == "serverRequest/resolved");
        let after = rest.split_off(at.unwrap());
        for line in rest {
            lab.codex.send(line).await;
        }
        let (id, params) = loop {
            if let Inbound::Request { id, method, params } = lab.next().await {
                assert_eq!(method, "session/request_permission");
                break (id, params);
            }
        };
        assert_eq!(params["sessionId"], THREAD);
        let call = &params["toolCall"];
        assert_eq!(call["locations"][0]["path"], "/work/project/asked.txt");
        let outcome = json!({"outcome": "selected", "optionId": "allow_once"});
        lab.rpc
            .respond(id, Ok(json!({ "outcome": outcome })))
            .unwrap();
        let answer = lab.codex.next().await;
        assert_eq!(answer["result"], json!({"decision": "accept"}));
        for line in after {
            lab.codex.send(line).await;
        }
        let (seen, idle) = lab.until_idle().await;
        assert_eq!(idle["stopReason"], "end_turn");
        // It was answered: nothing is taken back.
        assert!(!seen.iter().any(is_withdrawal));
    }

    #[tokio::test]
    async fn a_question_goes_to_the_person_and_the_answer_back() {
        let (mut lab, _) = Lab::open().await;
        let own = json!({"threadId": THREAD, "turnId": "u", "itemId": "i", "questions": [
            {"id": "store", "header": "Store", "question": "Which one?", "isOther": true, "isSecret": false,
             "options": [{"label": "SQLite", "description": ""}, {"label": "Postgres", "description": ""}]},
        ]});
        let servers = json!({"threadId": THREAD, "turnId": null, "serverName": "docs", "mode": "form",
            "_meta": null, "message": "Go on?", "requestedSchema": {"type": "object", "properties": {}}});
        for (method, params, content, told) in [
            (
                question::OWN,
                own,
                json!({"q0": "Postgres"}),
                json!({"answers": {"store": {"answers": ["Postgres"]}}}),
            ),
            (
                question::SERVERS,
                servers,
                json!({"answer": "yes"}),
                json!({"action": "accept", "content": null, "_meta": null}),
            ),
        ] {
            lab.codex
                .send(json!({"id": 9, "method": method, "params": params}))
                .await;
            let Inbound::Request { id, method, params } = lab.next().await else {
                panic!("the person is asked");
            };
            // Not as a permission, which `auto_allow` could answer.
            assert_eq!(method, elicitation::METHOD);
            assert_eq!(params["sessionId"], THREAD);
            let answer = json!({"action": "accept", "content": content});
            lab.rpc.respond(id, Ok(answer)).unwrap();
            assert_eq!(lab.codex.next().await["result"], told);
        }
    }

    #[tokio::test]
    async fn something_secret_is_not_asked_on_a_card() {
        let (mut lab, _) = Lab::open().await;
        let params = json!({"threadId": THREAD, "itemId": "i", "questions": [
            {"id": "key", "header": "Key", "question": "Your key?", "isSecret": true, "options": null},
        ]});
        lab.codex
            .send(json!({"id": 9, "method": question::OWN, "params": params}))
            .await;
        assert_eq!(lab.codex.next().await["result"], json!({"answers": {}}));
        let Inbound::Notification { params, .. } = lab.next().await else {
            panic!("the chat hears of it");
        };
        let title = params["update"]["title"].as_str().unwrap();
        assert!(title.contains("secret"), "{title}");
    }

    fn is_withdrawal(message: &Inbound) -> bool {
        matches!(message, Inbound::Notification { method, .. } if method == "$/cancel_request")
    }

    #[tokio::test]
    async fn stop_interrupts_ends_the_commands_and_takes_the_question_back() {
        let (mut lab, _) = Lab::open().await;
        let part = "stopped at a question";
        lab.prompt("go", &[("turn/start", begun(part))])
            .await
            .0
            .unwrap();
        let mut rest = turn(part);
        let asks = |line: &Value| line["method"] == "item/commandExecution/requestApproval";
        let after = rest.split_off(rest.iter().position(asks).unwrap() + 1);
        for line in rest {
            lab.codex.send(line).await;
        }
        while !matches!(lab.next().await, Inbound::Request { .. }) {}
        lab.rpc
            .notify("session/cancel", json!({"sessionId": THREAD}))
            .unwrap();
        // Refused a moment after the start, it is asked again.
        let early = json!({"error": {"code": -32600, "message": "no active turn to interrupt"}});
        let script = [
            ("turn/interrupt", early),
            ("turn/interrupt", json!({})),
            ("thread/backgroundTerminals/clean", json!({})),
        ];
        let told = Lab::answers(&mut lab.codex, &script).await;
        assert_eq!(told[0]["turnId"], begun(part)["turn"]["id"]);
        for line in after {
            lab.codex.send(line).await;
        }
        let (seen, idle) = lab.until_idle().await;
        assert_eq!(idle["stopReason"], "cancelled");
        assert_eq!(seen.iter().filter(|m| is_withdrawal(m)).count(), 1);
    }

    #[tokio::test]
    async fn a_message_during_a_turn_goes_into_it() {
        let (mut lab, _) = Lab::open().await;
        let part = "a steer";
        lab.prompt("go", &[("turn/start", begun(part))])
            .await
            .0
            .unwrap();
        let (taken, told) = lab.steer(message(&["and this"]), recorded_as).await;
        taken.unwrap();
        assert_eq!(told["expectedTurnId"], begun(part)["turn"]["id"]);
        assert!(told.get("model").is_none());
        for over in [
            "no active turn to steer",
            "expected active turn id `a` but found `b`",
        ] {
            let gone = json!({"error": {"code": -32600, "message": over}});
            let next = json!({"turn": {"id": "next", "status": "inProgress"}});
            let script = [("turn/steer", gone), ("turn/start", next)];
            let (taken, told) = lab.prompt("too late", &script).await;
            taken.unwrap();
            assert!(told[1].get("expectedTurnId").is_none());
            assert!(told[1].get("clientUserMessageId").is_none());
            assert_eq!(told[1]["input"][0]["text"], "too late");
            assert_eq!(told[1]["model"], "big");
        }
        // Any other refusal is one.
        let other = json!({"error": {"code": -32600, "message": "no"}});
        let (lost, _) = lab.prompt("again", &[("turn/steer", other)]).await;
        assert!(lost.is_err());
    }

    impl Lab {
        /// Codex starts the turn `id` by itself.
        async fn codex_starts(&mut self, id: &str) {
            let turn = json!({"id": id, "status": "inProgress"});
            let params = json!({"threadId": THREAD, "turn": turn});
            self.codex
                .send(json!({"method": "turn/started", "params": params}))
                .await;
            while !matches!(self.next().await, Inbound::State { .. }) {}
        }

        async fn codex_ends(&mut self, id: &str) {
            let turn = json!({"id": id, "status": "completed"});
            let params = json!({"threadId": THREAD, "turn": turn});
            self.codex
                .send(json!({"method": "turn/completed", "params": params}))
                .await;
        }
    }

    /// Prevents: a message Codex threw away at a Stop that counts as read.
    #[tokio::test]
    async fn a_message_codex_took_and_never_read_is_refused_before_the_turn_ends() {
        let (mut lab, _) = Lab::open().await;
        let turn = |status: &str| json!({"id": "a", "status": status});
        let start = json!({"turn": turn("inProgress")});
        lab.prompt("go", &[("turn/start", start)]).await.0.unwrap();
        let prompt = json!([{"type": "text", "text": "and this"}]);
        let params = json!({"sessionId": THREAD, "prompt": prompt});
        let (fence, answer) = lab.rpc.send_fenced("session/prompt", params);
        Lab::answers(&mut lab.codex, &[("turn/steer", json!({}))]).await;
        // Another message's record is not this one's.
        lab.codex.send(recorded_as("another")).await;
        let stopped = json!({"threadId": THREAD, "turn": turn("interrupted")});
        let stopped = json!({"method": "turn/completed", "params": stopped});
        lab.codex.send(stopped).await;
        let (seen, idle) = lab.until_idle().await;
        assert_eq!(idle["stopReason"], "cancelled");
        // Its answer comes first, or the worker would wait for another idle.
        assert!(seen.contains(&Inbound::Fence(fence)), "{seen:?}");
        let lost = answer.await.unwrap_err();
        assert!(
            matches!(&lost, RpcError::Remote { code: CANCELLED, message, .. }
                if message.contains("before Codex read")),
            "{lost}"
        );
    }

    /// Prevents: a chat that seems busy for a quarter of an hour, because the
    /// end of its last turn was taken for another one's.
    #[tokio::test]
    async fn a_turn_that_gave_way_to_none_still_ends() {
        for mode in [None, Some("read-only")] {
            let (mut lab, _) = Lab::open().await;
            let begun = json!({"turn": {"id": "a", "status": "inProgress"}});
            lab.prompt("go", &[("turn/start", begun)]).await.0.unwrap();
            let refuse = |message: &str| json!({"error": {"code": -32600, "message": message}});
            let mut script = vec![("turn/steer", refuse("no active turn to steer"))];
            if let Some(mode) = mode {
                let pick =
                    json!({"sessionId": THREAD, "configId": "mode", "value": mode, "type": "id"});
                lab.ask("session/set_config_option", pick, &[])
                    .await
                    .0
                    .unwrap();
                script = vec![("turn/interrupt", json!({}))];
            }
            script.push(("turn/start", refuse("no")));
            assert!(lab.prompt("more", &script).await.0.is_err());
            lab.codex_ends("a").await;
            let (_, idle) = lab.until_idle().await;
            assert_eq!(idle["stopReason"], "end_turn");
        }
    }

    /// Prevents: a message that runs in the mode the chat has left, because
    /// Codex had a turn of its own going, and one that is lost when that turn
    /// ended a moment before.
    #[tokio::test]
    async fn a_turn_codex_started_itself_gives_way_when_the_mode_changed() {
        let (mut lab, _) = Lab::open().await;
        let started = |id: &str| json!({"turn": {"id": id, "status": "inProgress"}});
        lab.prompt("go", &[("turn/start", started("a"))])
            .await
            .0
            .unwrap();
        lab.codex_ends("a").await;
        lab.until_idle().await;

        // With what the last message was told: into it.
        lab.codex_starts("own").await;
        let (taken, told) = lab.steer(message(&["same"]), recorded_as).await;
        taken.unwrap();
        assert_eq!(told["expectedTurnId"], "own");

        let pick =
            json!({"sessionId": THREAD, "configId": "mode", "value": "read-only", "type": "id"});
        lab.ask("session/set_config_option", pick, &[])
            .await
            .0
            .unwrap();
        let gone = json!({"error": {"code": -32600, "message": "no active turn to interrupt"}});
        let mut script = vec![("turn/interrupt", gone); STOP_TRIES];
        script.push(("turn/start", started("b")));
        let (taken, told) = lab.prompt("stricter", &script).await;
        taken.unwrap();
        assert_eq!(told[0]["turnId"], "own");
        let told = told.last().unwrap();
        assert_eq!(told["input"][0]["text"], "stricter");
        assert_eq!(told["sandboxPolicy"]["type"], "readOnly");

        // The end of the other one is not this one's.
        lab.codex_ends("own").await;
        lab.codex_ends("b").await;
        let (_, idle) = lab.until_idle().await;
        assert_eq!(idle["stopReason"], "end_turn");
        assert!(lab.inbound.try_recv().is_err());
    }

    /// Prevents: a message steered into a turn that runs with what an earlier
    /// one was told, after Codex refused the last.
    #[tokio::test]
    async fn after_a_refused_message_no_turn_counts_as_told() {
        let (mut lab, _) = Lab::open().await;
        let no = json!({"error": {"code": -32600, "message": "no"}});
        let (refused, _) = lab.prompt("go", &[("turn/start", no)]).await;
        assert!(refused.is_err());
        lab.codex_starts("own").await;
        let started = json!({"turn": {"id": "t", "status": "inProgress"}});
        let script = [("turn/interrupt", json!({})), ("turn/start", started)];
        lab.prompt("again", &script).await.0.unwrap();
    }

    #[tokio::test]
    async fn every_page_of_permission_profiles_is_read() {
        let mut lab = Lab::new();
        let agent = json!({"userAgent": "iii/0.179.0 (Linux)"});
        let hello = wire::initialize_params(Wire::V2);
        lab.ask("initialize", hello, &[("initialize", agent)])
            .await
            .0
            .unwrap();
        lab.codex.next().await;
        let mut script = around(Value::Null);
        script[1].1 = json!({"config": {"default_permissions": "second"}});
        script[2].1 = json!({"data": [{"id": "first"}], "nextCursor": "more"});
        script.insert(
            3,
            (
                "permissionProfile/list",
                json!({"data": [{"id": "second"}], "nextCursor": null}),
            ),
        );
        script.push(("thread/start", opened()));
        let (session, told) = lab.ask("session/new", json!({"cwd": "/w"}), &script).await;
        assert_eq!(told[3]["cursor"], "more");
        let mode = &session.unwrap()["configOptions"][0]["currentValue"];
        assert_eq!(*mode, "permission-profile:second");
    }

    /// Prevents: an approval of a sub-agent's, or a kind of question nobody
    /// here can show, that hangs its turn or counts as a yes.
    #[tokio::test]
    async fn what_cannot_be_shown_is_told_no_at_once() {
        let (mut lab, _) = Lab::open().await;
        let command = "item/commandExecution/requestApproval";
        for (method, thread, answer) in [
            (command, "another", Some(json!({"decision": "decline"}))),
            (
                "mcpServer/elicitation/request",
                THREAD,
                Some(json!({"action": "decline", "content": null, "_meta": null})),
            ),
            (
                "item/tool/requestUserInput",
                THREAD,
                Some(json!({"answers": {}})),
            ),
            ("made/up", THREAD, None),
        ] {
            let params = json!({"threadId": thread, "itemId": "i", "command": "ls"});
            lab.codex
                .send(json!({"id": 9, "method": method, "params": params}))
                .await;
            let told = lab.codex.next().await;
            assert_eq!(told["id"], 9);
            assert_eq!(told.get("result"), answer.as_ref(), "{method}");
            assert_eq!(told.get("error").is_some(), answer.is_none(), "{method}");
            let Inbound::Notification { params, .. } = lab.next().await else {
                panic!("the chat hears of it");
            };
            assert_eq!(params["update"]["sessionUpdate"], "notice");
        }
    }

    #[tokio::test]
    async fn what_a_sub_agent_does_is_not_the_chats() {
        let (mut lab, _) = Lab::open().await;
        let part = "a command";
        lab.prompt("go", &[("turn/start", begun(part))])
            .await
            .0
            .unwrap();
        for mut line in turn("think and say") {
            line["params"]["threadId"] = json!("another");
            lab.codex.send(line).await;
        }
        lab.play(part).await;
        let (seen, _) = lab.until_idle().await;
        let thought = |u: &Value| u["sessionUpdate"] == "agent_thought_chunk";
        assert!(!updates(&seen).iter().any(thought));
    }

    fn said(seen: &[Inbound]) -> String {
        let seen = updates(seen);
        let said = seen
            .iter()
            .filter(|u| u["sessionUpdate"] == "agent_message_chunk");
        said.filter_map(|u| u["content"]["text"].as_str()).collect()
    }

    #[tokio::test]
    async fn a_command_without_a_turn_answers_and_ends() {
        let (mut lab, _) = Lab::open().await;
        let named = [("thread/name/set", json!({}))];
        let (taken, told) = lab.prompt("/rename Herons", &named).await;
        taken.unwrap();
        assert_eq!(told[0], json!({"threadId": THREAD, "name": "Herons"}));
        let (seen, idle) = lab.until_idle().await;
        assert_eq!(idle["stopReason"], "end_turn");
        assert!(said(&seen).contains("Herons"));
        // Codex tells of the name, and the conversation takes it.
        lab.tell(
            "thread/name/updated",
            THREAD,
            json!({"threadName": "Herons"}),
        )
        .await;
        let Inbound::Notification { params, .. } = lab.next().await else {
            panic!("the name goes on");
        };
        assert_eq!(params["update"]["title"], "Herons");

        lab.prompt("/status", &[]).await.0.unwrap();
        let status = said(&lab.until_idle().await.0);
        assert!(
            status.contains("Model") && status.contains(THREAD),
            "{status}"
        );
        let refused = json!({"error": {"code": -32600, "message": "no"}});
        let (failed, _) = lab.prompt("/skills", &[("skills/list", refused)]).await;
        assert!(failed.is_err());
    }

    #[tokio::test]
    async fn plan_mode_goes_with_each_turn_until_it_is_off() {
        let (mut lab, _) = Lab::open().await;
        let turn = |id: &str| json!({"turn": {"id": id, "status": "inProgress"}});
        let done = |id: &str| json!({"turn": {"id": id, "status": "completed"}});
        let mut last = Value::Null;
        for (words, id, input, mode) in [
            ("go", "a", "go", None),
            ("/plan the move", "b", "the move", Some("plan")),
            ("and more", "c", "and more", Some("plan")),
        ] {
            let start = ("turn/start", turn(id));
            let script = match words.starts_with('/') {
                true => vec![("thread/settings/update", json!({})), start],
                false => vec![start],
            };
            let (_, told) = lab.prompt(words, &script).await;
            let told = told.last().unwrap();
            assert_eq!(told["input"][0]["text"], input);
            assert_eq!(told["collaborationMode"]["mode"].as_str(), mode);
            lab.tell("turn/completed", THREAD, done(id)).await;
            lab.until_idle().await;
            last = told["collaborationMode"].clone();
        }
        assert_eq!(last["settings"]["model"], "big");
        // Codex hears of it at once: this process may end before a message.
        let update = [("thread/settings/update", json!({}))];
        let (_, told) = lab.prompt("/plan", &update).await;
        assert_eq!(told[0]["collaborationMode"]["mode"], "default");
        assert!(said(&lab.until_idle().await.0).contains("off"));
        // Told so once more: Codex would keep it.
        let (_, told) = lab.prompt("do it", &[("turn/start", turn("d"))]).await;
        assert_eq!(told[0]["collaborationMode"]["mode"], "default");
    }

    /// Prevents: a review that runs with looser settings than the chat, one
    /// Stop doesn't reach, and the reviewer's form in the chat.
    #[tokio::test]
    async fn a_review_runs_as_the_chat_does_and_can_be_stopped() {
        let (mut lab, _) = Lab::open().await;
        let begun = json!({"turn": {"id": "answered", "status": "inProgress"}});
        let script = [
            ("thread/settings/update", json!({})),
            ("review/start", begun),
        ];
        let (taken, told) = lab.prompt("/review", &script).await;
        taken.unwrap();
        assert_eq!(told[0]["approvalPolicy"], "on-request");
        assert_eq!(told[0]["sandboxPolicy"]["type"], "workspaceWrite");
        assert_eq!(told[1]["target"], json!({"type": "uncommittedChanges"}));
        let item = |kind: &str, text: &str| json!({"item": {"type": kind, "id": format!("{kind}{text}"), "text": text, "review": "current changes"}});
        lab.tell("item/started", THREAD, item("enteredReviewMode", ""))
            .await;
        lab.tell("turn/started", THREAD, json!({"turn": {"id": "started"}}))
            .await;
        lab.tell(
            "item/agentMessage/delta",
            THREAD,
            json!({"itemId": "r", "delta": "{\"findings"}),
        )
        .await;
        lab.tell(
            "item/completed",
            THREAD,
            item("agentMessage", "{\"findings\": []}"),
        )
        .await;
        lab.tell("item/completed", THREAD, item("exitedReviewMode", ""))
            .await;
        lab.tell(
            "item/completed",
            THREAD,
            item("agentMessage", "One problem."),
        )
        .await;
        // Read before the stop, which goes another way.
        let mut seen = Vec::new();
        while said(&seen).is_empty() {
            seen.push(lab.next().await);
        }
        lab.rpc
            .notify("session/cancel", json!({"sessionId": THREAD}))
            .unwrap();
        let ends = [
            ("turn/interrupt", json!({})),
            ("thread/backgroundTerminals/clean", json!({})),
        ];
        let told = Lab::answers(&mut lab.codex, &ends).await;
        assert_eq!(told[0]["turnId"], "started");
        let over = json!({"turn": {"id": "answered", "status": "interrupted"}});
        lab.tell("turn/completed", THREAD, over).await;
        let (rest, idle) = lab.until_idle().await;
        assert_eq!(idle["stopReason"], "cancelled");
        seen.extend(rest);
        assert_eq!(said(&seen), "One problem.");
    }

    /// Prevents: a turn that never ends, and the next one that seems to fail.
    #[tokio::test]
    async fn a_review_that_never_begins_ends_with_codexs_words() {
        let (mut lab, _) = Lab::open().await;
        let turn = |id: &str| json!({"turn": {"id": id, "status": "inProgress"}});
        let script = [
            ("thread/settings/update", json!({})),
            ("review/start", turn("a")),
        ];
        let (taken, told) = lab.prompt("/review-branch main", &script).await;
        taken.unwrap();
        assert_eq!(told[1]["target"]["branch"], "main");
        let why = json!({"message": "not a git repository"});
        let failed = json!({"turnId": "a", "willRetry": false, "error": why});
        lab.tell("error", THREAD, failed.clone()).await;
        let (_, idle) = lab.until_idle().await;
        assert_eq!(idle["stopReason"], "error");
        assert_eq!(idle["error"]["message"], "not a git repository");

        for (own, reason) in [(false, "end_turn"), (true, "error")] {
            lab.prompt("go", &[("turn/start", turn("b"))])
                .await
                .0
                .unwrap();
            lab.tell("turn/started", THREAD, turn("b")).await;
            if own {
                let mut failed = failed.clone();
                failed["turnId"] = json!("b");
                lab.tell("error", THREAD, failed).await;
            }
            let over = json!({"turn": {"id": "b", "status": "failed", "error": why}});
            lab.tell("turn/completed", THREAD, over).await;
            assert_eq!(lab.until_idle().await.1["stopReason"], reason);
        }
    }

    /// Prevents: a command that ends the turn it was sent into, for the chat
    /// or for Codex.
    #[tokio::test]
    async fn a_command_leaves_the_work_that_runs_alone() {
        let (mut lab, _) = Lab::open().await;
        let turn = |id: &str, status: &str| json!({"turn": {"id": id, "status": status}});
        let start = [("turn/start", turn("a", "inProgress"))];
        lab.prompt("go", &start).await.0.unwrap();
        lab.tell("turn/started", THREAD, turn("a", "inProgress"))
            .await;
        for command in ["/status", "/compact", "/review"] {
            // Codex hears of none of them.
            lab.prompt(command, &[]).await.0.unwrap();
        }
        lab.tell(
            "item/completed",
            THREAD,
            json!({"item":
            {"type": "agentMessage", "id": "m", "text": "Still here."}}),
        )
        .await;
        lab.tell("turn/completed", THREAD, turn("a", "completed"))
            .await;
        // Its end is the first the chat hears of.
        let (seen, _) = lab.until_idle().await;
        let words = said(&seen);
        assert_eq!(words.matches("still at work").count(), 2, "{words}");
        assert!(words.ends_with("Still here."), "{words}");
        let ids = updates(&seen);
        let ids = ids.iter().filter_map(|u| u["messageId"].as_str());
        let ids: std::collections::HashSet<&str> = ids.collect();
        assert_eq!(ids.len(), 4);

        lab.prompt("/compact", &[("thread/compact/start", json!({}))])
            .await
            .0
            .unwrap();
        for (method, status) in [
            ("turn/started", "inProgress"),
            ("turn/completed", "completed"),
        ] {
            lab.tell(method, THREAD, turn("b", status)).await;
        }
        assert_eq!(lab.until_idle().await.1["stopReason"], "end_turn");
    }

    #[tokio::test]
    async fn a_stop_reaches_a_compaction_whose_turn_begins_after_it() {
        let (mut lab, _) = Lab::open().await;
        let compact = [("thread/compact/start", json!({}))];
        lab.prompt("/compact", &compact).await.0.unwrap();
        lab.rpc
            .notify("session/cancel", json!({"sessionId": THREAD}))
            .unwrap();
        let clean = ("thread/backgroundTerminals/clean", json!({}));
        Lab::answers(&mut lab.codex, std::slice::from_ref(&clean)).await;
        lab.tell("turn/started", THREAD, json!({"turn": {"id": "late"}}))
            .await;
        let ends = [("turn/interrupt", json!({})), clean];
        let told = Lab::answers(&mut lab.codex, &ends).await;
        assert_eq!(told[0]["turnId"], "late");
        let over = json!({"turn": {"id": "late", "status": "interrupted"}});
        lab.tell("turn/completed", THREAD, over).await;
        assert_eq!(lab.until_idle().await.1["stopReason"], "cancelled");
    }

    /// The chat's turn runs and has a sub-agent at work.
    async fn with_a_sub_agent() -> (Lab, String) {
        let (mut lab, _) = Lab::open().await;
        let begun = begun("a command");
        let turn = begun["turn"]["id"].as_str().unwrap().to_string();
        lab.prompt("go", &[("turn/start", begun)]).await.0.unwrap();
        let item = json!({"type": "subAgentActivity", "id": "s", "kind": "started",
            "agentThreadId": "child", "agentPath": "/root/file_writer"});
        lab.tell("item/started", THREAD, json!({ "item": item }))
            .await;
        let working = json!({"turn": {"id": "c", "status": "inProgress"}});
        lab.tell("turn/started", "child", working).await;
        (lab, turn)
    }

    /// Waits until the bridge has heard that the sub-agent is `state`: a Stop
    /// comes another way than what Codex says, so it could be read first.
    async fn child_is(lab: &mut Lab, state: &str) {
        loop {
            if let Inbound::Notification { params, .. } = lab.next().await
                && params["update"]["sessionUpdate"] == "subagent_update"
                && params["update"]["state"]["state"] == state
            {
                return;
            }
        }
    }

    fn child_asks() -> Value {
        json!({"id": 9, "method": "item/commandExecution/requestApproval", "params": {
            "threadId": "child", "turnId": "c", "itemId": "i", "kind": "command", "command": "ls",
            "cwd": "/work/project", "availableDecisions": ["accept", "decline"]}})
    }

    /// The next request to the worker.
    async fn request(lab: &mut Lab) -> (Value, Value) {
        loop {
            if let Inbound::Request { id, params, .. } = lab.next().await {
                return (id, params);
            }
        }
    }

    #[tokio::test]
    async fn a_sub_agent_has_a_chat_of_its_own_and_asks_by_its_name() {
        let (mut lab, _) = with_a_sub_agent().await;
        for _ in 0..2 {
            // Announced, and at work.
            loop {
                if let Inbound::Notification { params, .. } = lab.next().await
                    && params["update"]["sessionUpdate"] == "subagent_update"
                {
                    assert_eq!(params["sessionId"], THREAD);
                    assert_eq!(params["update"]["sessionId"], "child");
                    assert_eq!(params["update"]["title"], "file writer");
                    break;
                }
            }
        }
        let said = json!({"itemId": "m", "delta": "Looking"});
        lab.tell("item/agentMessage/delta", "child", said).await;
        let Inbound::Notification { params, .. } = lab.next().await else {
            panic!("its text goes to its chat");
        };
        assert_eq!(params["sessionId"], "child");
        assert_eq!(params["update"]["content"]["text"], "Looking");

        lab.codex.send(child_asks()).await;
        let (id, params) = request(&mut lab).await;
        assert_eq!(params["sessionId"], "child");
        let title = params[wire::V2_TITLE].as_str().unwrap();
        assert!(title.starts_with("Sub-agent “file writer”: "), "{title}");
        let outcome = json!({"outcome": {"outcome": "selected", "optionId": "allow_once"}});
        lab.rpc.respond(id, Ok(outcome)).unwrap();
        let told = lab.codex.next().await;
        assert_eq!(told["result"], json!({"decision": "accept"}));
    }

    /// Prevents: a sub-agent that waits for good, because the chat's turn
    /// ended with its question open.
    #[tokio::test]
    async fn a_sub_agents_question_outlives_the_chats_turn_and_not_its_own() {
        for (thread, turn, withdrawn) in [(THREAD, None, false), ("child", Some("c"), true)] {
            let (mut lab, own) = with_a_sub_agent().await;
            lab.codex.send(child_asks()).await;
            let (id, _) = request(&mut lab).await;
            let turn = turn.unwrap_or(&own);
            let ended = json!({"turn": {"id": turn, "status": "completed"}});
            lab.tell("turn/completed", thread, ended).await;
            // Nothing else comes after this one.
            lab.tell("warning", THREAD, json!({"message": "the last"}))
                .await;
            let mut taken = false;
            loop {
                let next = lab.next().await;
                taken |= is_withdrawal(&next);
                if let Inbound::Notification { params, .. } = next
                    && params["update"]["sessionUpdate"] == "notice"
                {
                    break;
                }
            }
            assert_eq!(taken, withdrawn, "{thread}");
            if !withdrawn {
                let cancelled = json!({"outcome": {"outcome": "cancelled"}});
                lab.rpc.respond(id, Ok(cancelled)).unwrap();
                let told = lab.codex.next().await;
                assert_eq!(told["id"], 9);
                // Not "cancel", which would stop it.
                assert_eq!(told["result"]["decision"], "decline");
                let Inbound::Notification { params, .. } = lab.next().await else {
                    panic!("the chat hears of it");
                };
                assert_eq!(params["update"]["sessionUpdate"], "notice");
            }
        }
    }

    #[test]
    fn a_long_name_never_takes_a_cards_room() {
        let ask = |call: usize| {
            let mut request = json!({"title": "Make edits?",
                "subject": {"type": "tool_call", "toolCall": {"title": "x".repeat(call)}}});
            by(&"n".repeat(40), &mut request);
            request["title"].as_str().unwrap().to_string()
        };
        assert!(ask(200).starts_with("Sub-agent “nnn"));
        assert_eq!(ask(260), "A sub-agent: Make edits?");
        let mut question = json!({"mode": "form", "message": ""});
        by("a\u{202e}b", &mut question);
        assert_eq!(question["message"], "A sub-agent asks.");
    }

    #[tokio::test]
    async fn stop_ends_the_sub_agents_too_and_one_that_starts_late() {
        let (mut lab, turn) = with_a_sub_agent().await;
        // Announced, and at work.
        child_is(&mut lab, "running").await;
        child_is(&mut lab, "running").await;
        lab.rpc
            .notify("session/cancel", json!({"sessionId": THREAD}))
            .unwrap();
        let ends = [
            ("turn/interrupt", json!({})),
            ("thread/backgroundTerminals/clean", json!({})),
        ];
        let told = Lab::answers(&mut lab.codex, &[&ends[..], &ends[..]].concat()).await;
        assert_eq!(told[0], json!({"threadId": THREAD, "turnId": turn}));
        assert_eq!(told[2], json!({"threadId": "child", "turnId": "c"}));
        assert_eq!(told[3]["threadId"], "child");
        let over = json!({"turn": {"id": "c", "status": "interrupted"}});
        lab.tell("turn/completed", "child", over).await;
        child_is(&mut lab, "idle").await;
        // At rest, only what it left running is ended.
        lab.rpc
            .notify("session/cancel", json!({"sessionId": THREAD}))
            .unwrap();
        let clean = ends[1].clone();
        let again = [ends[0].clone(), clean.clone(), clean];
        let told = Lab::answers(&mut lab.codex, &again).await;
        assert_eq!(told[2], json!({"threadId": "child"}));
        let late = json!({"turn": {"id": "d", "status": "inProgress"}});
        lab.tell("turn/started", "child", late).await;
        let told = Lab::answers(&mut lab.codex, &ends).await;
        assert_eq!(told[0], json!({"threadId": "child", "turnId": "d"}));
    }

    #[tokio::test]
    async fn an_old_thread_is_opened_again_out_of_the_archive_if_need_be() {
        let resume = json!({"sessionId": THREAD, "cwd": "/work/project"});
        let refuse = |message: &str| json!({"error": {"code": -32600, "message": message}});

        let (mut lab, _) = Lab::open().await;
        let mut script = around(Value::Null);
        script.push(("thread/resume", refuse("thread is archived")));
        script.push(("thread/unarchive", json!({})));
        script.push(("thread/resume", opened()));
        let (session, told) = lab.ask("session/resume", resume.clone(), &script).await;
        assert_eq!(session.unwrap()["sessionId"], THREAD);
        let told = told.last().unwrap();
        assert_eq!(told["threadId"], THREAD);
        assert_eq!(told["sandbox"], "read-only");
        assert_eq!(told["config"].as_object().unwrap().len(), 5);

        let mut script = around(Value::Null);
        script.push((
            "thread/resume",
            refuse("thread already has an active writer"),
        ));
        let (held, _) = lab.ask("session/resume", resume, &script).await;
        assert!(held.unwrap_err().in_use().is_some());
    }

    /// Prevents: programs installed because a skill names them, in a new
    /// chat or in one that is opened again.
    #[tokio::test]
    async fn no_thread_installs_what_a_skill_asks_for() {
        let (mut lab, started) = Lab::open().await;
        let archived = json!({"error": {"code": -32600, "message": "thread is archived"}});
        let mut script = around(Value::Null);
        let before = script.len();
        script.push(("thread/resume", archived));
        script.push(("thread/unarchive", json!({})));
        script.push(("thread/resume", opened()));
        let resume = json!({"sessionId": THREAD, "cwd": "/work/project"});
        let (session, told) = lab.ask("session/resume", resume, &script).await;
        session.unwrap();
        for opened in [&started, &told[before], &told[before + 2]] {
            let install = &opened["config"]["features.skill_mcp_dependency_install"];
            assert_eq!(*install, false, "{opened}");
        }
    }

    #[tokio::test]
    async fn a_skill_codex_has_goes_as_its_own_and_the_others_as_text() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let known = vec![("one", write(root, "one")), ("two", write(root, "two"))];
        let on = listed(root, &[("one", true)]);
        let mut lab = Lab::with_skills(Directory(Some(known)), on.clone()).await;
        let words = "/skill:one and /skill:two, please";
        let (one, two) = (block(root, "one"), block(root, "two"));
        let script = [
            ("skills/list", on),
            ("turn/start", json!({"turn": {"id": "a"}})),
        ];
        let sent = message(&[words, &one, &two]);
        let (taken, told) = lab.ask("session/prompt", sent, &script).await;
        taken.unwrap();
        assert_eq!(told[0]["cwds"], json!(["/work/project"]));
        // The words as they were, and each skill once.
        let expected = json!([as_text(words), as_item(root, "one"), as_text(&two)]);
        assert_eq!(told[1]["input"], expected);
    }

    impl Lab {
        /// Codex's side of one request, which it answers with `answer` after
        /// it said `first`.
        async fn answer_after(
            codex: &mut Fake,
            first: &[Value],
            method: &str,
            answer: Value,
        ) -> Value {
            let asked = codex.next().await;
            assert_eq!(asked["method"], method, "{asked}");
            for line in first {
                codex.send(line.clone()).await;
            }
            let mut answer = answer;
            answer["id"] = asked["id"].clone();
            codex.send(answer).await;
            asked["params"].clone()
        }
    }

    /// Prevents: a skill that is lost because Codex loads none in a turn that
    /// runs already.
    #[tokio::test]
    async fn into_a_turn_that_runs_a_skill_goes_as_text() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let known = vec![("one", write(root, "one"))];
        let on = listed(root, &[("one", true)]);
        let mut lab = Lab::with_skills(Directory(Some(known)), on.clone()).await;
        let mut tracker = TurnTracker::new(THREAD);
        let turn = |id: &str, status: &str| json!({"id": id, "status": status});
        let started = |id: &str| json!({"turn": turn(id, "inProgress")});
        lab.prompt("go", &[("turn/start", started("a"))])
            .await
            .0
            .unwrap();
        tracker.sent();
        assert_eq!(tracker.answered(true, true), None);
        let one = block(root, "one");
        let text = json!([as_text("and this"), as_text(&one)]);
        let sent = message(&["and this", &one]);

        let (taken, told) = lab.steer(sent.clone(), recorded_as).await;
        taken.unwrap();
        assert_eq!(told["input"], text);

        // That turn is over: the message starts one, which loads it.
        let over = json!({"error": {"code": -32600, "message": "no active turn to steer"}});
        let end = json!({"threadId": THREAD, "turn": turn("a", "completed")});
        let end = json!({"method": "turn/completed", "params": end});
        tracker.sent();
        let codex = &mut lab.codex;
        let (taken, told) = tokio::join!(lab.rpc.request("session/prompt", sent.clone()), async {
            let steered = Lab::answer_after(codex, &[end], "turn/steer", over).await;
            assert_eq!(steered["input"], text);
            let list = json!({"result": on});
            Lab::answer_after(codex, &[], "skills/list", list).await;
            let begun = json!({"result": started("b")});
            Lab::answer_after(codex, &[], "turn/start", begun).await
        });
        taken.unwrap();
        let expected = json!([as_text("and this"), as_item(root, "one")]);
        assert_eq!(told["input"], expected);
        // The first turn's end is told, and doesn't end the chat's.
        let (_, idle) = lab.until_idle().await;
        assert_eq!(tracker.state(THREAD, &idle), None);
        assert_eq!(tracker.answered(false, true), None);
        lab.codex_ends("b").await;
        let (seen, idle) = lab.until_idle().await;
        for message in &seen {
            if let Inbound::State { state, .. } = message {
                assert_eq!(tracker.state(THREAD, state), None);
            }
        }
        assert!(matches!(tracker.state(THREAD, &idle), Some(End::Idle(_))));

        // Codex begins one by itself while it is asked for its skills.
        let own = json!({"method": "turn/started", "params": {"threadId": THREAD, "turn": turn("own", "inProgress")}});
        let codex = &mut lab.codex;
        let (taken, told) = tokio::join!(lab.rpc.request("session/prompt", sent), async {
            let list = json!({"result": on});
            Lab::answer_after(codex, &[own], "skills/list", list).await;
            let told = Lab::answer_after(codex, &[], "turn/steer", json!({"result": {}})).await;
            let mark = told["clientUserMessageId"].as_str().unwrap();
            codex.send(recorded_as(mark)).await;
            told
        });
        taken.unwrap();
        assert_eq!(told["expectedTurnId"], "own");
        assert_eq!(told["input"], text);
    }

    /// Prevents: a skill that is lost because it was switched off since the
    /// last message.
    #[tokio::test]
    async fn codexs_skills_are_asked_for_again_with_each_message() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let known = vec![("one", write(root, "one"))];
        let on = listed(root, &[("one", true)]);
        let mut lab = Lab::with_skills(Directory(Some(known)), on).await;
        let one = block(root, "one");
        for (id, on) in [("a", true), ("b", false), ("c", true)] {
            let script = [
                ("skills/list", listed(root, &[("one", on)])),
                ("turn/start", json!({"turn": {"id": id}})),
            ];
            let (taken, told) = lab.ask("session/prompt", message(&[&one]), &script).await;
            taken.unwrap();
            let expected = match on {
                true => as_item(root, "one"),
                false => as_text(&one),
            };
            assert_eq!(told[1]["input"], json!([expected]), "{id}");
            lab.codex_ends(id).await;
            lab.until_idle().await;
            lab.codex
                .send(json!({"method": "skills/changed", "params": {}}))
                .await;
        }
    }

    /// Prevents: a skill the person keeps for Claude Code that Codex doesn't
    /// have, or has twice; and a chat that an older Codex can't open.
    #[tokio::test]
    async fn codex_gets_the_skills_of_one_more_folder() {
        let root = tempfile::tempdir().unwrap();
        let (claude, own) = (root.path().join("claude"), root.path().join("own"));
        write(&claude, "both");
        let double = json!([{"path": claude.join("both/SKILL.md"), "enabled": false}]);
        let unknown = json!({"error": {"code": -32600, "message": "unknown variant"}});
        for (answer, own_is_on, off) in [
            (json!({}), true, double.clone()),
            // The person switched Codex's own off: the copy doesn't bring it back.
            (json!({}), false, double),
            (unknown, true, Value::Null),
        ] {
            let before = listed(&own, &[("both", own_is_on)]);
            let mut after = before.clone();
            if off != Value::Null {
                let more = listed(&claude, &[("alone", true), ("both", true)]);
                let more = more["data"][0]["skills"].as_array().unwrap().clone();
                after["data"][0]["skills"]
                    .as_array_mut()
                    .unwrap()
                    .extend(more);
            }
            let mut lab = Lab::set(|options| {
                options.host = Some(Arc::new(Directory(Some(vec![]))));
                options.more_skills = Some(claude.clone());
            });
            let agent = json!({"userAgent": "iii/0.179.0 (Linux)"});
            let hello = wire::initialize_params(Wire::V2);
            let (hello, _) = lab.ask("initialize", hello, &[("initialize", agent)]).await;
            hello.unwrap();
            assert_eq!(lab.codex.next().await["method"], "initialized");
            let mut script = around(Value::Null);
            script.push(("skills/list", before));
            script.push(("skills/extraRoots/set", answer));
            script.push(("skills/list", after));
            script.push(("thread/start", opened()));
            let new = json!({"cwd": "/work/project", "mcpServers": []});
            let (session, told) = lab.ask("session/new", new, &script).await;
            session.unwrap();
            let set = &told[told.len() - 3];
            assert_eq!(*set, json!({"extraRoots": [claude]}));
            let opened = told.last().unwrap();
            assert_eq!(opened["config"]["skills.config"], off, "{opened}");
        }
    }

    /// Prevents: a skill that is lost because it was off when the thread was
    /// opened, which Codex goes by until it is opened again.
    #[tokio::test]
    async fn a_skill_switched_on_later_goes_as_text_until_the_thread_is_reopened() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let known = vec![("one", write(root, "one")), ("two", write(root, "two"))];
        let list = |one: bool| listed(root, &[("one", one), ("two", true)]);
        let mut lab = Lab::with_skills(Directory(Some(known)), list(false)).await;
        let one = block(root, "one");
        for (id, expected) in [("a", as_text(&one)), ("b", as_item(root, "one"))] {
            if id == "b" {
                let mut script = around(Value::Null);
                script.push(("skills/list", list(true)));
                script.push(("thread/resume", opened()));
                let resume = json!({"sessionId": THREAD, "cwd": "/work/project"});
                lab.ask("session/resume", resume, &script).await.0.unwrap();
            }
            let script = [
                ("skills/list", list(true)),
                ("turn/start", json!({"turn": {"id": id}})),
            ];
            let (taken, told) = lab.ask("session/prompt", message(&[&one]), &script).await;
            taken.unwrap();
            assert_eq!(told[1]["input"], json!([expected]), "{id}");
        }
    }

    /// Prevents: a turn that starts although the person pressed Stop while
    /// the message still waited, and a Stop that waits as long.
    #[tokio::test(start_paused = true)]
    async fn a_stop_while_skills_are_looked_up_keeps_the_message_back() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        write(root, "one");
        let on = listed(root, &[("one", true)]);
        // iii never answers.
        let mut lab = Lab::with_skills(Directory(None), on.clone()).await;
        let sent = message(&["go", &block(root, "one")]);
        let before = Instant::now();
        let codex = &mut lab.codex;
        let (stopped, behind, ()) = tokio::join!(
            lab.rpc.request("session/prompt", sent),
            lab.rpc.request("session/prompt", message(&["and this"])),
            async {
                Lab::answer_after(codex, &[], "skills/list", json!({"result": on})).await;
                let stop = json!({"sessionId": THREAD});
                lab.rpc.notify("session/cancel", stop).unwrap();
            }
        );
        assert!(matches!(
            stopped,
            Err(RpcError::Remote {
                code: CANCELLED,
                ..
            })
        ));
        assert!(before.elapsed() < Duration::from_secs(1));
        // Nor does one start with a message sent between the two.
        assert!(matches!(
            behind,
            Err(RpcError::Remote {
                code: CANCELLED,
                ..
            })
        ));
        // Stop cleans up earlier commands even without an active turn.
        let clean = [("thread/backgroundTerminals/clean", json!({}))];
        Lab::answers(&mut lab.codex, &clean).await;
        // The next one is the first message Codex hears of.
        let begun = json!({"turn": {"id": "a"}});
        let (taken, told) = lab.prompt("next", &[("turn/start", begun)]).await;
        taken.unwrap();
        assert_eq!(told[0]["input"], json!([as_text("next")]));
    }

    /// Prevents: a new chat whose first call is missing, and one whose worker
    /// was restarted that counts its last call twice: Codex tells it again as
    /// it opens the thread.
    #[tokio::test]
    async fn each_call_is_told_once_in_a_new_chat_and_in_an_old_one() {
        let part = "a command";
        for (old, told) in [(false, vec![20, 20]), (true, vec![20])] {
            let (mut lab, _) = Lab::open().await;
            if old {
                let resume = json!({"sessionId": THREAD, "cwd": "/work/project"});
                let mut script = around(Value::Null);
                script.push(("thread/resume", opened()));
                lab.ask("session/resume", resume, &script).await.0.unwrap();
                let mut usage = turn(part).into_iter();
                let usage = usage.find(|line| line["method"] == "thread/tokenUsage/updated");
                lab.codex.send(usage.unwrap()).await;
            }
            let sent = lab.prompt("go", &[("turn/start", begun(part))]).await;
            sent.0.unwrap();
            lab.play(part).await;
            let seen = updates(&lab.until_idle().await.0);
            let calls = seen.iter().filter(|u| u["sessionUpdate"] == "token_usage");
            let calls: Vec<&Value> = calls.map(|call| &call["usage"]["totalTokens"]).collect();
            assert_eq!(calls, told);
        }
    }

    #[tokio::test]
    async fn a_codex_that_is_signed_out_or_too_old_says_so() {
        let (mut lab, _) = Lab::open().await;
        let out = json!({"account": null, "requiresOpenaiAuth": true});
        let script = &around(out)[..1];
        let (refused, _) = lab.ask("session/new", json!({"cwd": "/w"}), script).await;
        assert!(refused.unwrap_err().is_auth_required());

        let mut lab = Lab::new();
        let old = json!({"userAgent": "iii/0.100.0 (Linux)"});
        let hello = wire::initialize_params(Wire::V2);
        let (refused, _) = lab.ask("initialize", hello, &[("initialize", old)]).await;
        let why = refused.unwrap_err().to_string();
        assert!(why.contains("0.100.0") && why.contains("0.156.0"), "{why}");
        // So the turn goes through the adapter instead.
        assert!(lab.rpc.refused_v2());

        let mut lab = Lab::new();
        let hello = wire::initialize_params(Wire::V2);
        let nameless = [("initialize", json!({}))];
        let (refused, _) = lab.ask("initialize", hello, &nameless).await;
        assert!(refused.unwrap_err().to_string().contains("userAgent"));
        assert!(lab.rpc.refused_v2());
    }

    #[tokio::test]
    async fn a_turn_that_fails_says_why() {
        for (error, code, words) in [
            (
                json!({"message": "Too many requests", "additionalDetails": "Try later.", "codexErrorInfo": "serverOverloaded"}),
                INTERNAL,
                "Too many requests Try later.",
            ),
            (
                json!({"message": "Sign in again", "codexErrorInfo": "unauthorized"}),
                SIGN_IN,
                "Sign in again",
            ),
            (
                json!({"message": "Try again at 6:49 AM.", "additionalDetails": "x", "codexErrorInfo": "usageLimitExceeded"}),
                LIMIT,
                "Try again at 6:49 AM.",
            ),
            (
                Value::Null,
                INTERNAL,
                "Codex ended this turn without saying why.",
            ),
        ] {
            let (mut lab, _) = Lab::open().await;
            let turn = json!({"turn": {"id": "t", "status": "inProgress"}});
            lab.prompt("go", &[("turn/start", turn)]).await.0.unwrap();
            let end = json!({"id": "t", "status": "failed", "error": error});
            let params = json!({"threadId": THREAD, "turn": end});
            lab.codex
                .send(json!({"method": "turn/completed", "params": params}))
                .await;
            let (_, idle) = lab.until_idle().await;
            assert_eq!(idle["stopReason"], "error");
            assert_eq!(idle["error"], json!({"code": code, "message": words}));
        }
    }

    /// Prevents: a chat that sleeps for hours ended as one that hangs.
    #[tokio::test(start_paused = true)]
    async fn a_sleep_is_told_again_until_it_is_over() {
        let (mut lab, _) = Lab::open().await;
        let turn = json!({"turn": {"id": "t", "status": "inProgress"}});
        lab.prompt("go", &[("turn/start", turn)]).await.0.unwrap();
        while !matches!(lab.next().await, Inbound::State { .. }) {}
        let item = json!({"type": "sleep", "id": "s", "durationMs": 600_000});
        let params = json!({"threadId": THREAD, "item": item});
        lab.codex
            .send(json!({"method": "item/started", "params": params}))
            .await;
        let mut told = 0;
        let wait = Duration::from_secs(3600);
        while let Ok(Some(message)) = tokio::time::timeout(wait, lab.inbound.recv()).await {
            told += usize::from(matches!(message, Inbound::State { .. }));
        }
        // Ten minutes and a little, once a minute.
        assert!((10..=12).contains(&told), "{told}");
    }

    #[tokio::test]
    async fn either_side_that_ends_ends_the_other() {
        let (mut lab, _) = Lab::open().await;
        lab.rpc.close_input();
        assert!(tokio::time::timeout(SOON, lab.codex.gone()).await.is_ok());

        let (lab, _) = Lab::open().await;
        let Lab { rpc, codex, .. } = lab;
        drop(codex);
        assert!(tokio::time::timeout(SOON, rpc.closed()).await.is_ok());
    }
}
