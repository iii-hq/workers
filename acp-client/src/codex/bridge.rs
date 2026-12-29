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

use super::ask::Ask;
use super::items::Items;
use super::models::{self, Model};
use super::modes::Modes;
use super::off::ToolsOff;
use super::peer::{Event, Peer, PeerError};
use super::picks::Picks;
use super::server::{self, OpenError};
use super::skill::{self, Enabled};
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

const PIPE_BYTES: usize = 64 * 1024;
const STOP_TRIES: usize = 4;
const STOP_AGAIN: Duration = Duration::from_millis(50);
/// What Codex says of a steer for a turn that is over: none runs, or one it
/// started itself since.
const TURN_OVER: [&str; 2] = ["no active turn", "expected active turn id"];
/// More pages than any list has: a cursor that never ends.
const MAX_PAGES: usize = 20;

const INTERNAL: i64 = -32603;
/// No version both sides speak: the worker then starts the agent another way.
const NO_VERSION: i64 = -32022;
const INVALID: i64 = -32602;
const NO_METHOD: i64 = -32601;
const SIGN_IN: i64 = -32000;
/// "Request cancelled": the worker then knows that Codex never got it.
const CANCELLED: i64 = -32800;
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
    /// What Codex waits for, by the id of the request to the worker: Codex's
    /// own id of its question beside it.
    asks: HashMap<u64, (Value, Ask)>,
    next_ask: u64,
}

/// The thread this connection opened.
struct Chat {
    thread: String,
    folder: String,
    picks: Picks,
    /// What iii tells the agent about itself; goes with the first message.
    note: Option<String>,
    /// The turn that runs.
    turn: Option<String>,
    /// What the last turn started here was told to run with. Codex keeps it
    /// for a turn it starts by itself.
    told: Option<Map<String, Value>>,
    items: Items,
    /// The sleep Codex announced, by its item, and when it is over.
    sleep: Option<(String, Instant)>,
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

    /// One line from the worker.
    async fn heard(&mut self, line: &str) {
        let Ok(Value::Object(mut frame)) = serde_json::from_str(line) else {
            return;
        };
        let params = frame.remove("params").unwrap_or(Value::Null);
        match (frame.remove("method"), frame.remove("id")) {
            (Some(Value::String(method)), Some(id)) => {
                let answer = self.request(&method, &params).await;
                let begun = method == "session/prompt" && answer.is_ok();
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
                if begun {
                    self.running().await;
                }
            }
            (Some(Value::String(method)), None) if method == "session/cancel" => {
                self.interrupt().await;
            }
            // The person's answer to a question of Codex's.
            (None, Some(id)) => {
                let asked = id.as_u64().and_then(|id| self.asks.remove(&id));
                if let Some((id, ask)) = asked {
                    let answer = ask.answer(frame.get("result"));
                    let _ = self.peer.answer(id, answer);
                }
            }
            _ => {}
        }
    }

    async fn request(&mut self, method: &str, params: &Value) -> Result<Value, Refusal> {
        match method {
            "initialize" => self.initialize().await,
            "session/new" => self.start(params).await,
            "session/resume" => self.resume(params).await,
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

    async fn initialize(&mut self) -> Result<Value, Refusal> {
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
            "authMethods": [],
        }))
    }

    /// What is the same for a new and an old thread: the account, the modes
    /// the folder's settings allow, the models and the skills.
    async fn look_around(&mut self, cwd: &Value) -> Result<(), Refusal> {
        let ask = |method: &'static str, params: Value| {
            let peer = self.peer.clone();
            async move { peer.request(method, params, SHORT).await }
        };
        let account = ask("account/read", json!({"refreshToken": false})).await?;
        if account["account"].is_null() && account["requiresOpenaiAuth"] == true {
            return Err(refusal(SIGN_IN, "Codex is not signed in."));
        }
        let config = ask("config/read", json!({"cwd": cwd, "includeLayers": false})).await?;
        // Older ones have neither.
        let profiles = self.profiles(cwd).await;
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

    /// The permission profiles Codex lists for a folder, all pages of them.
    async fn profiles(&self, cwd: &Value) -> Vec<Value> {
        let mut profiles = Vec::new();
        let mut params = json!({ "cwd": cwd });
        for _ in 0..MAX_PAGES {
            let page = self
                .peer
                .request("permissionProfile/list", params.clone(), SHORT);
            let Ok(page) = page.await else {
                break;
            };
            profiles.extend(page["data"].as_array().into_iter().flatten().cloned());
            if page["nextCursor"].is_null() || page["nextCursor"] == params["cursor"] {
                break;
            }
            params["cursor"] = page["nextCursor"].clone();
        }
        profiles
    }

    async fn start(&mut self, params: &Value) -> Result<Value, Refusal> {
        self.look_around(&params["cwd"]).await?;
        let opened = self
            .peer
            .request("thread/start", self.thread(params), START)
            .await?;
        self.opened(params, &opened)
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
            told: None,
            items: Items::default(),
            sleep: None,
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

    /// Sends a message: into the turn that runs, else as a new one.
    async fn prompt(&mut self, params: &Value) -> Result<Value, Refusal> {
        let mut words = input(&params["prompt"], &HashMap::new());
        if self.steer(params, &words).await? {
            return Ok(json!({}));
        }
        // A Stop read while an earlier message waited counts for this one
        // too: the chat has told the person that neither went out.
        if self.kept.iter().any(|line| is_stop(line)) {
            return Err(cancelled());
        }
        // Only now, as Codex loads a skill at the start of a turn and never
        // in one that runs.
        let skills = skill::picked(&params["prompt"]);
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
                words = input(&params["prompt"], &items);
            }
        }
        let peer = self.peer.clone();
        let (modes, models) = (self.modes.clone(), self.models.clone());
        let chat = self.chat(params)?;
        let picked = chat.picks.turn(&modes, &models);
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
        if chat.told.as_ref() != Some(&chat.picks.turn(&modes, &models)) {
            // One Codex started by itself, with what an earlier message was
            // told: a mode picked since counts from this message on.
            stop(&peer, &chat.thread, turn).await?;
            return Ok(false);
        }
        let told = json!({"threadId": chat.thread, "input": input, "expectedTurnId": turn});
        match peer.request("turn/steer", told, SHORT).await {
            // It ended a moment before, which this bridge has yet to hear.
            Err(PeerError::Refused { message, .. })
                if TURN_OVER.iter().any(|over| message.contains(over)) =>
            {
                Ok(false)
            }
            taken => {
                taken?;
                Ok(true)
            }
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

    /// Stop: ends the turn, and with it each command it left running.
    async fn interrupt(&mut self) {
        let Some(chat) = &self.chat else {
            return;
        };
        let Some(turn) = &chat.turn else {
            return;
        };
        let clean = json!({"threadId": chat.thread});
        let stopped = stop(&self.peer, &chat.thread, turn).await;
        let cleaned = self
            .peer
            .request("thread/backgroundTerminals/clean", clean, SHORT);
        // The worker ends its process then.
        if let Err(error) = stopped.and(cleaned.await.map(drop)) {
            tracing::debug!(%error, "Codex did not take the stop");
        }
    }

    async fn event(&mut self, event: Event) {
        match event {
            Event::Notification { method, params } => {
                if self.is_own(&params) {
                    self.told(&method, &params).await;
                }
            }
            Event::Request { id, method, params } => self.asked(id, &method, &params).await,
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
                if let Some(chat) = self.chat.as_mut() {
                    chat.items.event(method, params);
                    chat.turn = chat.turn.take().or(id);
                }
                self.running().await;
            }
            "turn/completed" => self.ended(&params["turn"]).await,
            "serverRequest/resolved" => self.taken_back(&params["requestId"]).await,
            _ => {
                let Some(chat) = self.chat.as_mut() else {
                    return;
                };
                chat.note_sleep(method, &params["item"]);
                let updates = chat.items.event(method, params);
                self.updates(updates).await;
            }
        }
    }

    async fn ended(&mut self, turn: &Value) {
        let Some(chat) = self.chat.as_mut() else {
            return;
        };
        if chat.turn.as_deref() != turn["id"].as_str() {
            return;
        }
        chat.turn = None;
        chat.sleep = None;
        let cut = turn["status"] != "completed";
        let mut updates = chat.items.finish(cut);
        let mut state = json!({"sessionUpdate": "state_update", "state": "idle"});
        state["stopReason"] = json!(match turn["status"].as_str() {
            Some("completed") => "end_turn",
            Some("interrupted") => "cancelled",
            _ => "error",
        });
        if state["stopReason"] == "error" {
            state["error"] = error(&turn["error"]);
        }
        updates.push(state);
        // Codex waits for none of them any more.
        let open: Vec<u64> = self.asks.keys().copied().collect();
        for id in open {
            self.withdraw(id).await;
        }
        self.updates(updates).await;
    }

    /// Codex asks something, and its turn stands still until it is answered.
    async fn asked(&mut self, id: Value, method: &str, params: &Value) {
        let own = self.is_own(params);
        let chat = self.chat.as_ref().filter(|_| own);
        let ask = chat.and_then(|chat| {
            let call = params["itemId"].as_str().and_then(|id| chat.items.call(id));
            let ask = Ask::new(method, params, call, &chat.folder)?;
            Some((chat.thread.clone(), ask))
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
            let who = if own {
                "Codex"
            } else {
                "A sub-agent of Codex's"
            };
            self.notice(&format!(
                "{who} asked something this way to run it can't show yet, so it was told no."
            ))
            .await;
            return;
        };
        let mut request = ask.request.clone();
        request["sessionId"] = json!(thread);
        let number = self.next_ask;
        self.next_ask += 1;
        self.asks.insert(number, (id, ask));
        self.send(json!({"jsonrpc": "2.0", "id": number,
            "method": "session/request_permission", "params": request}))
            .await;
    }

    /// Codex no longer waits for its question `id`: answered, or gone.
    async fn taken_back(&mut self, id: &Value) {
        let mut asks = self.asks.iter();
        let asked = asks.find(|(_, (asked, _))| asked == id);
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
        "mcpServer/elicitation/request" => {
            Some(json!({"action": "decline", "content": null, "_meta": null}))
        }
        _ => None,
    }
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
            (lab, told.pop().unwrap())
        }

        async fn prompt(
            &mut self,
            words: &str,
            script: &[(&str, Value)],
        ) -> (Result<Value, RpcError>, Vec<Value>) {
            self.ask("session/prompt", message(&[words]), script).await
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
        let (taken, told) = lab.prompt("and this", &[("turn/steer", json!({}))]).await;
        taken.unwrap();
        assert_eq!(told[0]["expectedTurnId"], begun(part)["turn"]["id"]);
        assert!(told[0].get("model").is_none());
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
        let (taken, told) = lab.prompt("same", &[("turn/steer", json!({}))]).await;
        taken.unwrap();
        assert_eq!(told[0]["expectedTurnId"], "own");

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
            ("item/tool/requestUserInput", THREAD, None),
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

        let script = [("turn/steer", json!({}))];
        let (taken, told) = lab.ask("session/prompt", sent.clone(), &script).await;
        taken.unwrap();
        assert_eq!(told[0]["input"], text);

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
            Lab::answer_after(codex, &[], "turn/steer", json!({"result": {}})).await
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
        // The next one is the first Codex hears of.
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
