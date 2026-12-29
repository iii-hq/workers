//! The ACP version a connection speaks. Builders that differ by version
//! live here, and so does the v2 normalizer: it turns what a v2 agent sends
//! into the v1 shapes the rest of the worker reads, plus the two signals v2
//! adds (a session's state and the end of a history replay). The turn-end
//! tracker decides when a v2 turn is over, since a v2 prompt answer only
//! says the message was taken in.

use std::collections::BTreeMap;
use std::time::Duration;

use base64::Engine;
use serde_json::{Map, Value, json};
use tokio::time::Instant;

/// A terminal's output kept for its tool card: the last 64 KiB.
pub(crate) const MAX_TERMINAL_BYTES: usize = 64 * 1024;
/// Streamed command output reaches the card at most this often per terminal.
const EMIT_EVERY: Duration = Duration::from_millis(100);
/// Calls and terminals kept per connection: their ids are the agent's.
const MAX_KEPT: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    V1,
    V2,
}

/// The version a new process is offered: 2 when the entry wants it
/// (`protocol`) and its agent has not `refused` it.
pub fn offer(protocol: u8, refused: bool) -> Wire {
    match protocol == 2 && !refused {
        true => Wire::V2,
        false => Wire::V1,
    }
}

/// Short requests use v1 for a bridge that offers resume but neither
/// history replay, session listing nor sign-out. V2 implies all three.
pub(crate) fn short_offer(entry: &crate::config::AgentEntry, refused: bool) -> Wire {
    offer(entry.protocol, refused || crate::pi::direct(entry))
}

pub fn initialize_params(wire: Wire) -> Value {
    let client = json!({"name": "iii-acp-client", "version": env!("CARGO_PKG_VERSION")});
    match wire {
        Wire::V1 => json!({
            "protocolVersion": 1,
            "clientCapabilities": {
                "fs": {"readTextFile": false, "writeTextFile": false},
                "terminal": false,
                "auth": {"terminal": true},
                "elicitation": {"form": {}},
                // ACP's sub-agents: an agent that knows it shows its own
                // sub-agents as child sessions; one that does not ignores it.
                "subagents": {},
                // The agent may send its notices and compaction updates.
                "session": {"notices": {}, "compaction": {}},
            },
            "clientInfo": client,
        }),
        // v2 has no fs or terminal client methods, and sub-agents need no marker.
        Wire::V2 => json!({
            "protocolVersion": 2,
            "info": client,
            "capabilities": {"auth": {"terminal": {}}, "elicitation": {"form": {}}},
        }),
    }
}

/// `initialize_params` that also say links can be shown. Only a sign-in's
/// process gets them: a link asked for in a chat cannot be shown there.
pub fn sign_in_params(wire: Wire) -> Value {
    let mut params = initialize_params(wire);
    let caps = match wire {
        Wire::V1 => "clientCapabilities",
        Wire::V2 => "capabilities",
    };
    params[caps]["elicitation"]["url"] = json!({});
    params
}

/// `option_type` is the option's own `type`: both versions name a boolean
/// value's type, v2 a select's too.
pub fn set_config_option(
    wire: Wire,
    session_id: &str,
    config_id: &str,
    option_type: Option<&str>,
    value: &str,
) -> Value {
    let mut params = json!({"sessionId": session_id, "configId": config_id, "value": value});
    if option_type == Some("boolean") {
        params["type"] = json!("boolean");
        params["value"] = json!(value == "true");
    } else if wire == Wire::V2 {
        params["type"] = json!("id");
    }
    params
}

/// The params that reopen the ACP session `session_id`: v1's
/// `session/resume` or `session/load`, v2's `session/resume`, which replays
/// the history from the start when `replay` is set.
pub fn reopen_params(wire: Wire, session_id: &str, cwd: &str, replay: bool) -> Value {
    let mut params = json!({"sessionId": session_id, "cwd": cwd, "mcpServers": []});
    if wire == Wire::V2 && replay {
        params["replayFrom"] = json!({"type": "start"});
    }
    params
}

/// A message from the agent, in v1 shape once normalized.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// A v2 `state_update`, raw.
    State {
        session_id: String,
        state: Value,
    },
    /// A v2 `replay_complete`.
    ReplayComplete {
        session_id: String,
    },
}

fn update(session_id: &str, update: Value) -> Frame {
    Frame::Notification {
        method: "session/update".into(),
        params: json!({"sessionId": session_id, "update": update}),
    }
}

type Key = (String, String);

#[derive(Debug, Default)]
struct Terminal {
    output: Vec<u8>,
    exited: bool,
    code: Option<i64>,
    signal: Option<String>,
    last_emit: Option<Instant>,
    /// Output the rate limit kept from its calls, for `Normalizer::flush`.
    unsent: bool,
    /// A final call showed it: once exited it can go.
    shown: bool,
    /// Its place in the order of arrival, for the cap.
    seq: u64,
}

impl Terminal {
    fn text(&self) -> String {
        let mut text = shown(&String::from_utf8_lossy(&self.output));
        let last = match (self.code, &self.signal) {
            (Some(code), _) if code != 0 => Some(format!("exit code {code}")),
            (None, Some(signal)) => Some(format!("killed by {signal}")),
            _ => None,
        };
        if let Some(last) = last {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&last);
        }
        text
    }

    fn set_output(&mut self, mut bytes: Vec<u8>) {
        let cut = bytes.len().saturating_sub(MAX_TERMINAL_BYTES);
        bytes.drain(..cut);
        if cut > 0 {
            // The cut may land inside a character: drop its continuation bytes.
            let partial = bytes.iter().take(3).take_while(|b| *b & 0xC0 == 0x80);
            let partial = partial.count();
            bytes.drain(..partial);
        }
        // A drain keeps the capacity: an oversized snapshot's would stay held.
        if bytes.capacity() > 2 * MAX_TERMINAL_BYTES {
            bytes.shrink_to_fit();
        }
        self.output = bytes;
    }
}

/// What a terminal shows of `text`: no escape sequences, and of a line a
/// bare `\r` rewrote, only its last text.
pub(crate) fn shown(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let lines = plain(&text);
    let lines = lines.split('\n').map(|line| {
        let line = line.trim_end_matches('\r');
        line.rsplit('\r').next().unwrap_or(line)
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// `text` without its escape sequences: CSI (`ESC [` up to a final byte),
/// the strings (`ESC ]`, `P`, `X`, `^`, `_` up to BEL or `ESC \`), and the
/// short ones (`ESC` and one character, intermediates first).
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        // A control character is never eaten: it starts over or stays text.
        match chars.next_if(|c| *c >= ' ') {
            Some('[') => {
                while let Some(c) = chars.next_if(|c| (' '..='~').contains(c)) {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']' | 'P' | 'X' | '^' | '_') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            Some(' '..='/') => {
                while chars.next_if(|c| (' '..='/').contains(c)).is_some() {}
                chars.next_if(|c| *c >= ' ');
            }
            // Any other character goes with the ESC, as does an ESC at the end.
            _ => {}
        }
    }
    out
}

#[derive(Debug, Default)]
struct Call {
    /// The terminals its content last showed; other items are not kept.
    terminals: Vec<String>,
    /// Its status was passed on: completed or failed.
    done: bool,
    /// A final status kept back until its terminal's output comes.
    held: Option<Value>,
    /// Its place in the order of arrival, for the cap.
    seq: u64,
}

impl Call {
    fn terminals(&self) -> impl Iterator<Item = &str> {
        self.terminals.iter().map(String::as_str)
    }
}

/// The ids of the terminals v2 `content` shows.
fn terminal_ids(content: &[Value]) -> Vec<String> {
    let terminals = content.iter().filter(|item| item["type"] == "terminal");
    let ids = terminals.filter_map(|item| item["terminalId"].as_str());
    ids.map(str::to_string).collect()
}

/// Drops entries past `MAX_KEPT`: finished ones first, oldest first, so a
/// long-running call or terminal outlives newer finished ones.
fn cap<V>(map: &mut BTreeMap<Key, V>, order: impl Fn(&V) -> (bool, u64)) {
    while map.len() > MAX_KEPT {
        let oldest = map.iter().min_by_key(|(_, v)| order(v));
        let oldest = oldest.map(|(key, _)| key.clone()).expect("not empty");
        map.remove(&oldest);
    }
}

/// What a v2 connection holds between frames. Keys are (sessionId, id):
/// Codex gives a call and its terminal the same id, and children share the
/// connection.
#[derive(Debug, Default)]
pub struct Normalizer {
    terminals: BTreeMap<Key, Terminal>,
    calls: BTreeMap<Key, Call>,
    /// The root session whose history replays.
    replay: Option<String>,
    /// Calls and terminals seen so far, for their order of arrival.
    seen: u64,
}

impl Normalizer {
    /// One frame the agent sent, a notification or a request, as zero or
    /// more v1-shaped frames and the v2 signals.
    pub fn inbound(&mut self, frame: Frame, now: Instant) -> Vec<Frame> {
        match frame {
            Frame::Notification { method, mut params } if method == "session/update" => {
                let session = params["sessionId"].as_str().map(str::to_string);
                match (session, params.get_mut("update").map(Value::take)) {
                    (Some(session), Some(Value::Object(u))) => self.update(&session, u, now),
                    (_, u) => {
                        if let Some(u) = u {
                            params["update"] = u;
                        }
                        vec![Frame::Notification { method, params }]
                    }
                }
            }
            Frame::Request { id, method, params } if method == "session/request_permission" => {
                let params = permission_request(params);
                vec![Frame::Request { id, method, params }]
            }
            frame => vec![frame],
        }
    }

    /// The agent answered a request this connection sent: `result` is
    /// `None` for an error answer. `session_id` is the request's, when it
    /// named one. Returns what goes before the answer.
    pub fn answer(
        &mut self,
        method: &str,
        session_id: Option<&str>,
        result: Option<&mut Value>,
    ) -> Vec<Frame> {
        let mut out = Vec::new();
        // A replay that ends without `replay_complete` was cut short.
        if method == "session/resume"
            && session_id.is_some()
            && self.replay.as_deref() == session_id
        {
            out.extend(self.end_replay());
        }
        let Some(result) = result else {
            return out;
        };
        if matches!(
            method,
            "session/new" | "session/resume" | "session/set_config_option"
        ) && let Some(options) = result.get_mut("configOptions")
        {
            v1_options(options);
        }
        if matches!(method, "session/new" | "session/resume") {
            let session = result["sessionId"].as_str().or(session_id);
            let commands = result.get("availableCommands").filter(|c| c.is_array());
            if let (Some(session), Some(commands)) = (session, commands) {
                out.push(update(
                    session,
                    json!({"sessionUpdate": "available_commands_update", "availableCommands": commands}),
                ));
            }
        }
        out
    }

    /// A request this connection sends: a `session/resume` with
    /// `replayFrom` starts a replay of that root session.
    pub fn sent(&mut self, method: &str, params: &Value) {
        let replays = params.get("replayFrom").is_some_and(|r| !r.is_null());
        if method == "session/resume"
            && replays
            && let Some(session) = params["sessionId"].as_str()
        {
            self.replay = Some(session.to_string());
        }
    }

    fn update(&mut self, session: &str, mut u: Map<String, Value>, now: Instant) -> Vec<Frame> {
        let kind = u
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        match kind.as_str() {
            "agent_message" | "agent_thought" | "user_message" => {
                let chunk = format!("{kind}_chunk");
                let blocks = u.get("content").and_then(Value::as_array);
                blocks
                    .into_iter()
                    .flatten()
                    .map(|block| {
                        update(
                            session,
                            json!({"sessionUpdate": chunk, "messageId": u.get("messageId"), "content": block}),
                        )
                    })
                    .collect()
            }
            "tool_call_update" => self.tool_call(session, u),
            "terminal_update" => self.terminal(session, &u, now),
            "terminal_output_chunk" => self.chunk(session, &u, now),
            "plan_update" => {
                let plan = u.get("plan").cloned().unwrap_or_default();
                let plan = match plan["type"].as_str() {
                    Some("items") => json!({"sessionUpdate": "plan", "entries": plan["entries"]}),
                    Some("markdown") => {
                        let lines = plan["content"].as_str().unwrap_or_default().lines();
                        let lines = lines.map(str::trim).filter(|l| !l.is_empty());
                        let entries: Vec<Value> = (lines.clone())
                            .take(crate::transcript::MAX_PLAN_ENTRIES)
                            .map(|l| json!({"content": l, "status": "pending"}))
                            .collect();
                        // Past the card's cap only the count is kept.
                        json!({"sessionUpdate": "plan", "entries": entries, "total": lines.count()})
                    }
                    _ => return vec![update(session, Value::Object(u))],
                };
                vec![update(session, plan)]
            }
            "config_option_update" => {
                if let Some(options) = u.get_mut("configOptions") {
                    v1_options(options);
                }
                vec![update(session, Value::Object(u))]
            }
            "state_update" => vec![Frame::State {
                session_id: session.to_string(),
                state: Value::Object(u),
            }],
            "replay_complete" => {
                let mut out = Vec::new();
                if self.replay.as_deref() == Some(session) {
                    out = self.end_replay();
                }
                out.push(Frame::ReplayComplete {
                    session_id: session.to_string(),
                });
                out
            }
            _ => vec![update(session, Value::Object(u))],
        }
    }

    /// A v2 tool call upsert: `tool_call` the first time, its terminal and
    /// diff content as v1 text and paths.
    fn tool_call(&mut self, session: &str, mut u: Map<String, Value>) -> Vec<Frame> {
        let Some(id) = u
            .get("toolCallId")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return vec![update(session, Value::Object(u))];
        };
        let cleared = u.get("content").is_some_and(Value::is_null);
        // v2 clears with `null`; v1 readers take a missing key as unchanged.
        u.retain(|_, v| !v.is_null());
        if cleared {
            u.insert("content".into(), json!([]));
        }
        let key = (session.to_string(), id);
        let first = !self.calls.contains_key(&key);
        let call = self.call(&key);
        let content = u.get("content").and_then(Value::as_array).cloned();
        if let Some(content) = &content {
            call.terminals = terminal_ids(content);
        }
        let terminals = call.terminals.clone();
        let reaches_end = matches!(
            u.get("status").and_then(Value::as_str),
            Some("completed" | "failed")
        );
        let unfinished = terminals.iter().any(|t| {
            let key = (session.to_string(), t.clone());
            self.terminals.get(&key).is_none_or(|t| !t.exited)
        });
        let call = self.calls.get_mut(&key).expect("inserted above");
        if reaches_end && self.replay.is_some() && unfinished {
            // A replay sends a command's final status before its output.
            call.held = u.remove("status");
        } else if reaches_end {
            call.done = true;
            call.held = None;
        }
        let content = match content {
            Some(content) => Some(self.v1_content(session, &content)),
            None if reaches_end && !terminals.is_empty() => {
                Some(self.terminal_content(session, &terminals))
            }
            None => None,
        };
        if let Some(content) = content {
            u.insert("content".into(), Value::Array(content));
        }
        let kind = if first {
            "tool_call"
        } else {
            "tool_call_update"
        };
        u.insert("sessionUpdate".into(), json!(kind));
        let out = vec![update(session, Value::Object(u))];
        self.sweep();
        out
    }

    fn terminal(&mut self, session: &str, u: &Map<String, Value>, now: Instant) -> Vec<Frame> {
        let Some(id) = u.get("terminalId").and_then(Value::as_str) else {
            return vec![];
        };
        let terminal = self.terminal_mut(session, id);
        // An empty snapshot is no output: a replay primes each terminal with one.
        let data = u
            .get("output")
            .and_then(|o| o["data"].as_str())
            .and_then(decode)
            .filter(|bytes| !bytes.is_empty());
        let has_output = data.is_some();
        if let Some(bytes) = data {
            terminal.set_output(bytes);
        }
        let exit = u.get("exitStatus").filter(|e| e.is_object());
        if let Some(exit) = exit {
            terminal.exited = true;
            terminal.code = exit["exitCode"].as_i64();
            terminal.signal = exit["signal"].as_str().map(str::to_string);
        }
        if !has_output && exit.is_none() {
            return vec![];
        }
        terminal.last_emit = Some(now);
        terminal.unsent = false;
        let out = self.emit(session, id, true);
        self.sweep();
        out
    }

    fn chunk(&mut self, session: &str, u: &Map<String, Value>, now: Instant) -> Vec<Frame> {
        let id = u.get("terminalId").and_then(Value::as_str);
        let bytes = u.get("data").and_then(Value::as_str).and_then(decode);
        let (Some(id), Some(bytes)) = (id, bytes) else {
            return vec![];
        };
        let terminal = self.terminal_mut(session, id);
        let mut output = std::mem::take(&mut terminal.output);
        output.extend(bytes);
        terminal.set_output(output);
        // Later output waits for the next chunk, a flush, the exit or the final status.
        terminal.unsent = terminal
            .last_emit
            .is_some_and(|at| now.saturating_duration_since(at) < EMIT_EVERY);
        if terminal.unsent {
            return vec![];
        }
        terminal.last_emit = Some(now);
        self.emit(session, id, false)
    }

    /// The updates a chunk would have sent, for each terminal whose output
    /// the rate limit kept back and whose interval has passed by `now`.
    pub fn flush(&mut self, now: Instant) -> Vec<Frame> {
        let due: Vec<Key> = self
            .terminals
            .iter()
            .filter(|(_, t)| {
                t.unsent
                    && t.last_emit
                        .is_none_or(|at| now.saturating_duration_since(at) >= EMIT_EVERY)
            })
            .map(|(key, _)| key.clone())
            .collect();
        let mut out = Vec::new();
        for (session, id) in due {
            let terminal = self.terminal_mut(&session, &id);
            terminal.unsent = false;
            terminal.last_emit = Some(now);
            out.extend(self.emit(&session, &id, false));
        }
        out
    }

    /// A `tool_call_update` with the content of each call that shows the
    /// terminal `id` and is not done; `release` passes on a held status.
    fn emit(&mut self, session: &str, id: &str, release: bool) -> Vec<Frame> {
        let calls: Vec<(String, Vec<String>)> = self
            .calls
            .iter()
            .filter(|((s, _), c)| s == session && !c.done && c.terminals().any(|t| t == id))
            .map(|((_, call), c)| (call.clone(), c.terminals.clone()))
            .collect();
        let mut out = Vec::new();
        for (call_id, terminals) in calls {
            // shortcut: this content replaces the call's whole content with its terminals, keep the other items once a call shows a terminal beside a diff or text.
            let content = self.terminal_content(session, &terminals);
            let mut u = json!({"sessionUpdate": "tool_call_update", "toolCallId": call_id, "content": content});
            let call = self
                .calls
                .get_mut(&(session.to_string(), call_id))
                .expect("listed above");
            if release && let Some(status) = call.held.take() {
                call.done = true;
                u["status"] = status;
            }
            out.push(update(session, u));
        }
        out
    }

    fn end_replay(&mut self) -> Vec<Frame> {
        self.replay = None;
        let held: Vec<(Key, Vec<String>)> = self
            .calls
            .iter()
            .filter(|(_, c)| c.held.is_some())
            .map(|(key, c)| (key.clone(), c.terminals.clone()))
            .collect();
        let mut out = Vec::new();
        for ((session, id), terminals) in held {
            let content = self.terminal_content(&session, &terminals);
            let call = self
                .calls
                .get_mut(&(session.clone(), id.clone()))
                .expect("listed above");
            call.done = true;
            let status = call.held.take();
            out.push(update(
                &session,
                json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status, "content": content}),
            ));
        }
        self.sweep();
        out
    }

    /// The call `key`, new at first sight; the oldest goes past the cap.
    fn call(&mut self, key: &Key) -> &mut Call {
        if !self.calls.contains_key(key) {
            self.seen += 1;
            let call = Call {
                seq: self.seen,
                ..Call::default()
            };
            self.calls.insert(key.clone(), call);
            cap(&mut self.calls, |c| (!c.done, c.seq));
        }
        self.calls.get_mut(key).expect("inserted above")
    }

    /// The terminal `id` of `session`, new at first sight; the oldest goes
    /// past the cap.
    fn terminal_mut(&mut self, session: &str, id: &str) -> &mut Terminal {
        let key = (session.to_string(), id.to_string());
        if !self.terminals.contains_key(&key) {
            self.seen += 1;
            let terminal = Terminal {
                seq: self.seen,
                ..Terminal::default()
            };
            self.terminals.insert(key.clone(), terminal);
            cap(&mut self.terminals, |t| (!t.exited, t.seq));
        }
        self.terminals.get_mut(&key).expect("inserted above")
    }

    /// The terminals `ids` as v1 content: each as its output so far.
    fn terminal_content(&self, session: &str, ids: &[String]) -> Vec<Value> {
        let items: Vec<Value> = ids
            .iter()
            .map(|id| json!({"type": "terminal", "terminalId": id}))
            .collect();
        self.v1_content(session, &items)
    }

    /// v2 `content` as v1 reads it: a terminal as its output so far (left
    /// out while empty), a diff as one item per change. `path` is the
    /// transcript's line; `changes` holds the paths alone, for what the edits
    /// level allows: the old path of a move, and a path that is no string.
    fn v1_content(&self, session: &str, content: &[Value]) -> Vec<Value> {
        let mut out = Vec::new();
        for item in content {
            match item["type"].as_str() {
                Some("terminal") => {
                    let key = (
                        session.to_string(),
                        item["terminalId"].as_str().unwrap_or_default().to_string(),
                    );
                    let text = self.terminals.get(&key).map(Terminal::text);
                    if let Some(text) = text.filter(|t| !t.is_empty()) {
                        out.push(
                            json!({"type": "content", "content": {"type": "text", "text": text}}),
                        );
                    }
                }
                // One that names no change goes on as it is: what it changes
                // cannot be read.
                Some("diff") if item["changes"].as_array().is_some_and(|c| !c.is_empty()) => {
                    let changes = item["changes"].as_array().into_iter().flatten();
                    out.extend(changes.map(|c| {
                        let paths = json!({"path": c["path"], "oldPath": c["oldPath"]});
                        json!({"type": "diff", "path": c["path"], "changes": [paths]})
                    }));
                }
                _ => out.push(item.clone()),
            }
        }
        out
    }

    /// Drops a call once it is done and its terminals exited, and a
    /// terminal once it exited, a final call showed it and no call left
    /// shows it: a call may come after its terminal exited.
    fn sweep(&mut self) {
        for ((session, _), call) in self.calls.iter().filter(|(_, c)| c.done) {
            for id in call.terminals() {
                let key = (session.clone(), id.to_string());
                if let Some(terminal) = self.terminals.get_mut(&key) {
                    terminal.shown = true;
                }
            }
        }
        let terminals = &self.terminals;
        self.calls.retain(|(session, _), call| {
            !call.done
                || call.terminals().any(|t| {
                    terminals
                        .get(&(session.clone(), t.to_string()))
                        .is_some_and(|t| !t.exited)
                })
        });
        let calls = &self.calls;
        self.terminals.retain(|(session, id), terminal| {
            !terminal.exited
                || !terminal.shown
                || calls
                    .iter()
                    .any(|((s, _), c)| s == session && c.terminals().any(|t| t == id))
        });
    }
}

fn decode(data: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(data).ok()
}

/// v2 option keys as v1 names them: `configId` is `id`, `groupId` is `group`.
fn v1_options(options: &mut Value) {
    let Some(options) = options.as_array_mut() else {
        return;
    };
    for option in options.iter_mut().filter_map(Value::as_object_mut) {
        for (v2, v1) in [("configId", "id"), ("groupId", "group")] {
            if let Some(value) = option.remove(v2) {
                option.insert(v1.into(), value);
            }
        }
        if let Some(nested) = option.get_mut("options") {
            v1_options(nested);
        }
    }
}

/// Where a v2 permission request's `title` and `description` go in its v1
/// shape. Only the normalizer sets them: a request's own are dropped, here
/// on v2 and at the turn on v1.
pub const V2_TITLE: &str = "_v2Title";
pub const V2_DESCRIPTION: &str = "_v2Description";

/// A v2 permission request in v1 shape: the subject's tool call as
/// `toolCall`, with the agent's `title` and `description` kept beside it.
fn permission_request(mut params: Value) -> Value {
    let Some(map) = params.as_object_mut() else {
        return params;
    };
    for (v2, kept) in [("title", V2_TITLE), ("description", V2_DESCRIPTION)] {
        // Only this move sets them: the agent's own copies never count.
        map.remove(kept);
        if let Some(value) = map.remove(v2) {
            map.insert(kept.into(), value);
        }
    }
    if let Some(subject) = map.remove("subject")
        && subject["type"] == "tool_call"
        && let Some(call) = subject.get("toolCall")
    {
        map.insert("toolCall".into(), call.clone());
    }
    params
}

/// Why a v2 turn ended.
#[derive(Debug, Clone, PartialEq)]
pub enum End {
    /// The `state_update` that ended it: `idle` with a `stopReason`.
    Idle(Value),
    /// The turn's own prompt was answered with an error: at once, or at
    /// the idle of a turn that had started.
    PromptError,
}

#[derive(Debug)]
struct Candidate {
    state: Value,
    /// No prompt was answered ok after it.
    after_ok: bool,
}

/// Decides when a v2 turn ends. A prompt answer only says the message was
/// taken in; an `idle` with a `stopReason` is the end, once no prompt waits
/// and that idle is not one left from before the prompt.
#[derive(Debug)]
pub struct TurnTracker {
    session_id: String,
    sent: bool,
    waiting: usize,
    busy: bool,
    cancelled: bool,
    /// The own prompt failed after its turn started: the turn's tail and
    /// idle come next, and the idle ends it.
    failed: bool,
    candidate: Option<Candidate>,
}

impl TurnTracker {
    /// For the conversation's own ACP session: a child's state never counts.
    pub fn new(session_id: &str) -> TurnTracker {
        TurnTracker {
            session_id: session_id.to_string(),
            sent: false,
            waiting: 0,
            busy: false,
            cancelled: false,
            failed: false,
            candidate: None,
        }
    }

    /// A `session/prompt` went out: the turn's own, or a steer.
    pub fn sent(&mut self) {
        self.sent = true;
        self.waiting += 1;
    }

    /// A prompt was answered; `own` is the turn's first prompt. An error to
    /// a steer does not end the turn.
    pub fn answered(&mut self, own: bool, ok: bool) -> Option<End> {
        self.waiting = self.waiting.saturating_sub(1);
        if !ok && own {
            if self.busy && self.candidate.is_none() {
                self.failed = true;
                return None;
            }
            return Some(End::PromptError);
        }
        if ok && let Some(candidate) = &mut self.candidate {
            candidate.after_ok = false;
        }
        self.check()
    }

    /// `session/cancel` went out: the next end candidate ends the turn,
    /// even with a prompt waiting.
    pub fn cancel(&mut self) -> Option<End> {
        self.cancelled = true;
        self.check()
    }

    pub fn state(&mut self, session_id: &str, state: &Value) -> Option<End> {
        if session_id != self.session_id || !self.sent {
            return None;
        }
        match state["state"].as_str() {
            Some("running" | "requires_action") => {
                self.busy = true;
                self.candidate = None;
            }
            // An idle without a stop reason is a snapshot, not an end.
            Some("idle") if state.get("stopReason").is_some_and(|r| !r.is_null()) => {
                self.candidate = Some(Candidate {
                    state: state.clone(),
                    after_ok: true,
                });
            }
            _ => {}
        }
        self.check()
    }

    // Codex answers a prompt before its final idle, so only an idle after the last ok answer ends the turn.
    fn check(&mut self) -> Option<End> {
        let candidate = self.candidate.as_ref()?;
        if self.failed {
            self.candidate = None;
            return Some(End::PromptError);
        }
        let ends = self.cancelled || (self.waiting == 0 && candidate.after_ok);
        ends.then(|| End::Idle(self.candidate.take().expect("checked").state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Instant {
        Instant::now()
    }

    #[test]
    fn only_an_entry_that_wants_v2_and_was_not_refused_is_offered_2() {
        assert_eq!(offer(2, false), Wire::V2);
        assert_eq!(offer(2, true), Wire::V1);
        assert_eq!(offer(1, false), Wire::V1);
    }

    fn v2(n: &mut Normalizer, session: &str, u: Value, at: Instant) -> Vec<Frame> {
        let params = json!({"sessionId": session, "update": u});
        n.inbound(
            Frame::Notification {
                method: "session/update".into(),
                params,
            },
            at,
        )
    }

    /// The `update` of each frame, for frames that are session updates.
    fn updates(frames: &[Frame]) -> Vec<Value> {
        frames
            .iter()
            .map(|f| match f {
                Frame::Notification { params, .. } => params["update"].clone(),
                other => panic!("not an update: {other:?}"),
            })
            .collect()
    }

    fn b64(text: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(text)
    }

    #[test]
    fn initialize_v1_is_unchanged_and_v2_uses_the_new_names() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            initialize_params(Wire::V1),
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false,
                    "auth": {"terminal": true},
                    "elicitation": {"form": {}},
                    "subagents": {},
                    "session": {"notices": {}, "compaction": {}},
                },
                "clientInfo": {"name": "iii-acp-client", "version": version},
            })
        );
        assert_eq!(
            initialize_params(Wire::V2),
            json!({
                "protocolVersion": 2,
                "info": {"name": "iii-acp-client", "version": version},
                "capabilities": {"auth": {"terminal": {}}, "elicitation": {"form": {}}},
            })
        );
    }

    #[test]
    fn only_the_sign_in_says_it_shows_links() {
        for (wire, caps) in [(Wire::V1, "clientCapabilities"), (Wire::V2, "capabilities")] {
            let mut expected = initialize_params(wire);
            assert_eq!(expected[caps]["elicitation"].get("url"), None);
            expected[caps]["elicitation"]["url"] = json!({});
            assert_eq!(sign_in_params(wire), expected);
        }
    }

    #[test]
    fn set_config_option_names_the_value_type_on_v2() {
        assert_eq!(
            set_config_option(Wire::V1, "s", "model", Some("select"), "gpt-5"),
            json!({"sessionId": "s", "configId": "model", "value": "gpt-5"})
        );
        assert_eq!(
            set_config_option(Wire::V2, "s", "model", Some("select"), "gpt-5"),
            json!({"sessionId": "s", "configId": "model", "type": "id", "value": "gpt-5"})
        );
        assert_eq!(
            set_config_option(Wire::V2, "s", "fast-mode", Some("boolean"), "true"),
            json!({"sessionId": "s", "configId": "fast-mode", "type": "boolean", "value": true})
        );
    }

    #[test]
    fn a_boolean_option_is_set_as_a_boolean_on_both_versions() {
        for wire in [Wire::V1, Wire::V2] {
            assert_eq!(
                set_config_option(wire, "s", "fast-mode", Some("boolean"), "true"),
                json!({"sessionId": "s", "configId": "fast-mode", "type": "boolean", "value": true})
            );
        }
    }

    #[test]
    fn reopen_replays_from_the_start_only_on_v2_when_asked() {
        let base = json!({"sessionId": "s", "cwd": "/w", "mcpServers": []});
        assert_eq!(reopen_params(Wire::V1, "s", "/w", true), base);
        assert_eq!(reopen_params(Wire::V2, "s", "/w", false), base);
        let mut replay = base.clone();
        replay["replayFrom"] = json!({"type": "start"});
        assert_eq!(reopen_params(Wire::V2, "s", "/w", true), replay);
    }

    #[test]
    fn chunks_pass_and_entity_frames_become_chunks() {
        let mut n = Normalizer::default();
        let at = now();
        let chunk = json!({"messageId": "item-agent-1", "content": {"text": "Hello!", "type": "text"}, "sessionUpdate": "agent_message_chunk"});
        assert_eq!(updates(&v2(&mut n, "t", chunk.clone(), at)), [chunk]);
        let empty = json!({"messageId": "client-user-1", "content": [], "_meta": null, "sessionUpdate": "user_message"});
        assert_eq!(v2(&mut n, "t", empty, at), []);
        let full = json!({"sessionUpdate": "agent_thought", "messageId": "m", "content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]});
        assert_eq!(
            updates(&v2(&mut n, "t", full, at)),
            [
                json!({"sessionUpdate": "agent_thought_chunk", "messageId": "m", "content": {"type": "text", "text": "a"}}),
                json!({"sessionUpdate": "agent_thought_chunk", "messageId": "m", "content": {"type": "text", "text": "b"}}),
            ]
        );
    }

    #[test]
    fn plans_become_v1_plans() {
        let mut n = Normalizer::default();
        let at = now();
        let items = json!({"plan": {"planId": "codex-structured-plan", "entries": [{"content": "Add the mapping", "priority": "medium", "status": "in_progress"}], "type": "items"}, "sessionUpdate": "plan_update"});
        assert_eq!(
            updates(&v2(&mut n, "t", items, at)),
            [
                json!({"sessionUpdate": "plan", "entries": [{"content": "Add the mapping", "priority": "medium", "status": "in_progress"}]})
            ]
        );
        let markdown = json!({"plan": {"planId": "plan-item-1", "content": "1. Add the mapping.", "type": "markdown"}, "sessionUpdate": "plan_update"});
        assert_eq!(
            updates(&v2(&mut n, "t", markdown, at)),
            [
                json!({"sessionUpdate": "plan", "entries": [{"content": "1. Add the mapping.", "status": "pending"}], "total": 1})
            ]
        );
    }

    #[test]
    fn config_options_are_renamed_in_updates_and_answers() {
        let mut n = Normalizer::default();
        let grouped = json!([{"options": [{"groupId": "letters", "name": "Letters", "options": [{"value": "a", "name": "A"}]}], "type": "select", "configId": "grouped", "currentValue": "a"}]);
        let renamed = json!([{"options": [{"group": "letters", "name": "Letters", "options": [{"value": "a", "name": "A"}]}], "type": "select", "id": "grouped", "currentValue": "a"}]);
        let u = json!({"sessionUpdate": "config_option_update", "configOptions": grouped});
        assert_eq!(
            updates(&v2(&mut n, "t", u, now())),
            [json!({"sessionUpdate": "config_option_update", "configOptions": renamed})]
        );

        let mut answer = json!({"configOptions": grouped});
        assert_eq!(
            n.answer("session/set_config_option", Some("t"), Some(&mut answer)),
            []
        );
        assert_eq!(answer, json!({"configOptions": renamed}));
    }

    #[test]
    fn setup_answers_carry_their_commands_as_an_update_first() {
        let mut n = Normalizer::default();
        let commands = json!([{"name": "mcp", "description": "Show the status of the MCP servers, or reconnect them.", "input": {"hint": "[reconnect]", "type": "text"}, "type": "command"}]);
        let mut new = json!({"sessionId": "thread-1", "configOptions": [{"configId": "model", "type": "select", "currentValue": "gpt-5", "options": []}], "availableCommands": commands});
        let before = n.answer("session/new", None, Some(&mut new));
        assert_eq!(
            before,
            [update(
                "thread-1",
                json!({"sessionUpdate": "available_commands_update", "availableCommands": commands})
            )]
        );
        assert_eq!(new["configOptions"][0]["id"], "model");

        let mut resumed = json!({"availableCommands": commands});
        let before = n.answer("session/resume", Some("thread-1"), Some(&mut resumed));
        assert_eq!(updates(&before)[0]["availableCommands"], commands);

        let mut init = json!({"protocolVersion": 2, "capabilities": {}});
        assert_eq!(n.answer("initialize", None, Some(&mut init)), []);
        assert_eq!(init, json!({"protocolVersion": 2, "capabilities": {}}));
        assert_eq!(n.answer("session/new", None, None), []);
    }

    #[test]
    fn other_kinds_pass_unchanged() {
        let mut n = Normalizer::default();
        let at = now();
        for u in [
            json!({"used": 1200, "size": 200000, "cost": {"amount": 0.25, "currency": "USD"}, "sessionUpdate": "usage_update"}),
            json!({"sessionId": "thread-1:subagent:worker", "title": "Worker", "capabilities": {}, "sessionUpdate": "subagent_update"}),
            json!({"messageId": "m", "content": {"type": "text", "text": "x"}, "sessionUpdate": "session_message_chunk"}),
            json!({"availableCommands": [], "sessionUpdate": "available_commands_update"}),
            json!({"title": "Earlier session", "_meta": null, "sessionUpdate": "session_info_update"}),
            json!({"severity": "warning", "title": "t", "sessionUpdate": "notice"}),
        ] {
            assert_eq!(updates(&v2(&mut n, "t", u.clone(), at)), [u]);
        }
        let other = Frame::Notification {
            method: "auth/status_update".into(),
            params: json!({"state": "unauthenticated"}),
        };
        assert_eq!(n.inbound(other.clone(), at), [other]);
    }

    #[test]
    fn state_and_replay_complete_are_signals() {
        let mut n = Normalizer::default();
        let state = json!({"stopReason": "end_turn", "background": [], "state": "idle", "sessionUpdate": "state_update"});
        assert_eq!(
            v2(&mut n, "thread-1", state.clone(), now()),
            [Frame::State {
                session_id: "thread-1".into(),
                state
            }]
        );
        assert_eq!(
            v2(
                &mut n,
                "thread-1",
                json!({"sessionUpdate": "replay_complete"}),
                now()
            ),
            [Frame::ReplayComplete {
                session_id: "thread-1".into()
            }]
        );
    }

    #[test]
    fn a_tool_call_is_new_at_first_sight_and_drops_cleared_keys() {
        let mut n = Normalizer::default();
        let at = now();
        let first = json!({"toolCallId": "call-1", "title": "Read", "kind": "read", "status": "in_progress", "locations": null, "sessionUpdate": "tool_call_update"});
        assert_eq!(
            updates(&v2(&mut n, "t", first, at)),
            [
                json!({"toolCallId": "call-1", "title": "Read", "kind": "read", "status": "in_progress", "sessionUpdate": "tool_call"})
            ]
        );
        let clear = json!({"toolCallId": "call-1", "content": null, "locations": null, "sessionUpdate": "tool_call_update"});
        assert_eq!(
            updates(&v2(&mut n, "t", clear, at)),
            [json!({"toolCallId": "call-1", "content": [], "sessionUpdate": "tool_call_update"})]
        );
    }

    #[test]
    fn a_diff_becomes_one_item_per_path() {
        let mut n = Normalizer::default();
        let diff = json!({"changes": [{"oldPath": "/workspace/old-name.ts", "path": "/workspace/new-name.ts", "operation": "move"}, {"path": "/workspace/b.ts", "operation": "add"}, {"operation": "other"}], "patch": {"format": "git_patch", "text": "diff --git"}, "_meta": {"kind": "update"}, "type": "diff"});
        let u = json!({"toolCallId": "e", "kind": "edit", "status": "completed", "content": [diff, {"type": "content", "content": {"type": "text", "text": "ok"}}], "sessionUpdate": "tool_call_update"});
        assert_eq!(
            updates(&v2(&mut n, "t", u, now()))[0]["content"],
            json!([
                {"type": "diff", "path": "/workspace/new-name.ts", "changes": [{"path": "/workspace/new-name.ts", "oldPath": "/workspace/old-name.ts"}]},
                {"type": "diff", "path": "/workspace/b.ts", "changes": [{"path": "/workspace/b.ts", "oldPath": null}]},
                {"type": "diff", "path": null, "changes": [{"path": null, "oldPath": null}]},
                {"type": "content", "content": {"type": "text", "text": "ok"}},
            ])
        );
    }

    /// The edits level reads what an earlier v2 update named as the agent
    /// sent it: the old path of a move, and a change with no path.
    #[test]
    fn the_edits_level_sees_what_a_v2_diff_names() {
        use crate::allow::{self, ChatFolder, Named};
        use crate::config::AutoAllow;
        use std::path::PathBuf;
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let (proj, out) = (root.join("proj"), root.join("out"));
        std::fs::create_dir(&proj).unwrap();
        let file = proj.join("a.txt");
        let call = json!({"toolCallId": "e", "kind": "move", "locations": [{"path": file}]});
        let asks = json!({"sessionId": "t", "toolCall": call});
        // Whether the request passes after an update of its call with `changes`.
        let allowed = |changes: Value| {
            let diff = json!({"type": "diff", "changes": changes});
            let u = json!({"toolCallId": "e", "kind": "move", "status": "in_progress", "content": [diff], "sessionUpdate": "tool_call_update"});
            let mut named = Named::default();
            for update in updates(&v2(&mut Normalizer::default(), "t", u, now())) {
                named.note(Some("t"), &update);
            }
            allow::allows(
                AutoAllow::Edits,
                &asks,
                ChatFolder::at(&proj).as_ref(),
                &named,
            )
        };
        let moved = |from: PathBuf| json!([{"operation": "move", "oldPath": from, "path": file}]);
        assert!(allowed(moved(proj.join("b.txt"))));
        assert!(!allowed(moved(out.join("b.txt"))));
        assert!(!allowed(
            json!([{"operation": "modify", "path": file}, {"operation": "other"}])
        ));
        // A diff that names no change: what it changes cannot be read.
        assert!(!allowed(json!([])));
    }

    #[test]
    fn streamed_terminal_output_reaches_its_call_at_most_every_100_ms() {
        let mut n = Normalizer::default();
        let t0 = now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let cmd = json!({"terminalId": "item-shell", "command": "npm test", "cwd": "/workspace", "sessionUpdate": "terminal_update"});
        assert_eq!(v2(&mut n, "t", cmd, at(0)), []);
        let call = json!({"toolCallId": "item-shell", "title": "npm test", "kind": "execute", "status": "in_progress", "content": [{"terminalId": "item-shell", "type": "terminal"}], "rawInput": {"command": "npm test", "cwd": "/workspace"}, "sessionUpdate": "tool_call_update"});
        let out = updates(&v2(&mut n, "t", call, at(0)));
        assert_eq!(out[0]["sessionUpdate"], "tool_call");
        assert_eq!(out[0]["content"], json!([]), "no output yet");

        let chunk = |text: &str| json!({"terminalId": "item-shell", "data": b64(text), "sessionUpdate": "terminal_output_chunk"});
        let text = |frames: &[Frame]| updates(frames)[0]["content"][0]["content"]["text"].clone();
        let first = v2(&mut n, "t", chunk("PASS a.test.ts\r\n"), at(10));
        assert_eq!(text(&first), "PASS a.test.ts\n");
        assert_eq!(v2(&mut n, "t", chunk("PASS b\r\n"), at(60)), [], "too soon");
        let later = v2(&mut n, "t", chunk("PASS c\r\n"), at(110));
        assert_eq!(text(&later), "PASS a.test.ts\nPASS b\nPASS c\n");

        // The exit is not rate limited and carries a failing code.
        let exit = json!({"terminalId": "item-shell", "exitStatus": {"exitCode": 2, "signal": null}, "sessionUpdate": "terminal_update"});
        let exited = v2(&mut n, "t", exit, at(115));
        assert_eq!(
            updates(&exited),
            [json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "item-shell",
                "content": [{"type": "content", "content": {"type": "text", "text": "PASS a.test.ts\nPASS b\nPASS c\nexit code 2"}}],
            })]
        );
        let done = json!({"toolCallId": "item-shell", "status": "completed", "sessionUpdate": "tool_call_update"});
        let done = updates(&v2(&mut n, "t", done, at(116)));
        assert_eq!(done[0]["status"], "completed");
        assert_eq!(
            done[0]["content"][0]["content"]["text"],
            "PASS a.test.ts\nPASS b\nPASS c\nexit code 2"
        );
        // Exited and done: nothing is kept.
        assert!(n.calls.is_empty() && n.terminals.is_empty());
    }

    #[test]
    fn a_flush_sends_output_held_back_by_the_rate_limit_once() {
        let mut n = Normalizer::default();
        let t0 = now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let call = json!({"toolCallId": "c", "status": "in_progress", "content": [{"terminalId": "c", "type": "terminal"}], "sessionUpdate": "tool_call_update"});
        v2(&mut n, "t", call, t0);
        let chunk = |text: &str| json!({"terminalId": "c", "data": b64(text), "sessionUpdate": "terminal_output_chunk"});
        assert_eq!(updates(&v2(&mut n, "t", chunk("a\n"), at(0))).len(), 1);
        assert_eq!(v2(&mut n, "t", chunk("b\n"), at(10)), [], "too soon");
        assert_eq!(n.flush(at(20)), [], "still too soon");
        assert_eq!(
            updates(&n.flush(at(110))),
            [json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "c",
                "content": [{"type": "content", "content": {"type": "text", "text": "a\nb\n"}}],
            })]
        );
        assert_eq!(n.flush(at(500)), [], "nothing new");
    }

    #[test]
    fn a_final_status_carries_output_held_back_by_the_rate_limit() {
        let mut n = Normalizer::default();
        let t0 = now();
        let call = json!({"toolCallId": "c", "status": "in_progress", "content": [{"terminalId": "c", "type": "terminal"}], "sessionUpdate": "tool_call_update"});
        v2(&mut n, "t", call, t0);
        let chunk = |text: &str| json!({"terminalId": "c", "data": b64(text), "sessionUpdate": "terminal_output_chunk"});
        v2(&mut n, "t", chunk("a\n"), t0);
        assert_eq!(v2(&mut n, "t", chunk("b\n"), t0), []);
        let done =
            json!({"toolCallId": "c", "status": "failed", "sessionUpdate": "tool_call_update"});
        let done = updates(&v2(&mut n, "t", done, t0));
        assert_eq!(done[0]["content"][0]["content"]["text"], "a\nb\n");
        assert_eq!(done[0]["status"], "failed");
    }

    #[test]
    fn terminal_output_keeps_the_last_64_kib() {
        let mut n = Normalizer::default();
        let t0 = now();
        let call = json!({"toolCallId": "c", "content": [{"terminalId": "c", "type": "terminal"}], "sessionUpdate": "tool_call_update"});
        v2(&mut n, "t", call, t0);
        let big = format!("{}tail", "x".repeat(MAX_TERMINAL_BYTES));
        let u = json!({"terminalId": "c", "output": {"data": b64(&big)}, "sessionUpdate": "terminal_update"});
        let text = updates(&v2(&mut n, "t", u, t0))[0]["content"][0]["content"]["text"].clone();
        let text = text.as_str().unwrap();
        assert_eq!(text.len(), MAX_TERMINAL_BYTES);
        assert!(text.ends_with("xtail"));
    }

    #[test]
    fn an_oversized_terminal_output_gives_back_its_memory() {
        let mut t = Terminal::default();
        t.set_output(vec![b'x'; 1 << 20]);
        assert_eq!(t.output.len(), MAX_TERMINAL_BYTES);
        assert!(t.output.capacity() <= 2 * MAX_TERMINAL_BYTES);
    }

    fn replay_frames() -> Vec<Value> {
        vec![
            json!({"messageId": "client-user-1", "content": [], "_meta": null, "sessionUpdate": "user_message"}),
            json!({"messageId": "client-user-1", "content": {"text": "Inserted via session/prompt", "type": "text"}, "sessionUpdate": "user_message_chunk"}),
            json!({"terminalId": "item-cmd-1", "command": "ls", "cwd": "/workspace", "_meta": null, "sessionUpdate": "terminal_update"}),
            json!({"toolCallId": "item-cmd-1", "name": null, "title": "ls", "kind": "execute", "status": "completed", "content": [{"terminalId": "item-cmd-1", "type": "terminal"}], "locations": null, "rawInput": {"command": "ls", "cwd": "/workspace"}, "rawOutput": null, "capabilities": null, "_meta": null, "sessionUpdate": "tool_call_update"}),
            json!({"terminalId": "item-cmd-1", "output": {"data": "UkVBRE1FLm1kDQo="}, "exitStatus": {"exitCode": 0, "signal": null}, "sessionUpdate": "terminal_update"}),
        ]
    }

    #[test]
    fn a_replay_holds_a_final_status_until_its_terminal_output() {
        let mut n = Normalizer::default();
        n.sent(
            "session/resume",
            &reopen_params(Wire::V2, "thread-1", "/workspace", true),
        );
        let at = now();
        let out: Vec<Frame> = replay_frames()
            .into_iter()
            .flat_map(|u| v2(&mut n, "thread-1", u, at))
            .collect();
        assert_eq!(
            updates(&out),
            [
                json!({"messageId": "client-user-1", "content": {"text": "Inserted via session/prompt", "type": "text"}, "sessionUpdate": "user_message_chunk"}),
                json!({"toolCallId": "item-cmd-1", "title": "ls", "kind": "execute", "content": [], "rawInput": {"command": "ls", "cwd": "/workspace"}, "sessionUpdate": "tool_call"}),
                json!({"sessionUpdate": "tool_call_update", "toolCallId": "item-cmd-1", "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "README.md\n"}}]}),
            ]
        );
        assert_eq!(
            v2(
                &mut n,
                "thread-1",
                json!({"sessionUpdate": "replay_complete"}),
                at
            ),
            [Frame::ReplayComplete {
                session_id: "thread-1".into()
            }]
        );
        assert!(n.calls.is_empty() && n.terminals.is_empty());
    }

    #[test]
    fn a_replays_priming_empty_output_is_not_output() {
        let mut n = Normalizer::default();
        n.sent(
            "session/resume",
            &reopen_params(Wire::V2, "thread-1", "/workspace", true),
        );
        let at = now();
        let frames = [
            json!({"terminalId": "item-cmd-1", "command": "ls", "cwd": "/workspace", "_meta": null, "sessionUpdate": "terminal_update"}),
            json!({"toolCallId": "item-cmd-1", "title": "ls", "kind": "execute", "status": "completed", "content": [{"terminalId": "item-cmd-1", "type": "terminal"}], "sessionUpdate": "tool_call_update"}),
            json!({"terminalId": "item-cmd-1", "output": {"data": ""}, "sessionUpdate": "terminal_update"}),
            json!({"terminalId": "item-cmd-1", "data": b64("README.md\r\n"), "sessionUpdate": "terminal_output_chunk"}),
            json!({"terminalId": "item-cmd-1", "exitStatus": {"exitCode": 0, "signal": null}, "sessionUpdate": "terminal_update"}),
        ];
        let out: Vec<Value> = frames
            .into_iter()
            .flat_map(|u| updates(&v2(&mut n, "thread-1", u, at)))
            .collect();
        let last = out.last().unwrap();
        assert_eq!(last["status"], "completed", "{out:?}");
        assert_eq!(last["content"][0]["content"]["text"], "README.md\n");
        assert!(
            out.iter()
                .all(|u| u["content"] != json!([]) || u.get("status").is_none()),
            "no status goes out with empty content: {out:?}"
        );
    }

    #[test]
    fn a_call_that_comes_after_its_terminal_exited_shows_the_output() {
        let mut n = Normalizer::default();
        let at = now();
        for u in [
            json!({"terminalId": "c", "command": "ls", "sessionUpdate": "terminal_update"}),
            json!({"terminalId": "c", "output": {"data": b64("a.txt\n")}, "exitStatus": {"exitCode": 0, "signal": null}, "sessionUpdate": "terminal_update"}),
        ] {
            assert_eq!(v2(&mut n, "t", u, at), []);
        }
        let call = json!({"toolCallId": "c", "status": "completed", "content": [{"terminalId": "c", "type": "terminal"}], "sessionUpdate": "tool_call_update"});
        let out = updates(&v2(&mut n, "t", call, at));
        assert_eq!(out[0]["content"][0]["content"]["text"], "a.txt\n");
        // Shown by a final call: nothing is kept.
        assert!(n.calls.is_empty() && n.terminals.is_empty());
    }

    #[test]
    fn a_markdown_plan_is_one_entry_per_line() {
        let mut n = Normalizer::default();
        let markdown = json!({"plan": {"planId": "p", "content": "# Plan\n\n1. Add the mapping.\n   \n2. Test it.\n", "type": "markdown"}, "sessionUpdate": "plan_update"});
        assert_eq!(
            updates(&v2(&mut n, "t", markdown, now()))[0]["entries"],
            json!([
                {"content": "# Plan", "status": "pending"},
                {"content": "1. Add the mapping.", "status": "pending"},
                {"content": "2. Test it.", "status": "pending"},
            ])
        );
    }

    #[test]
    fn a_long_markdown_plan_keeps_what_the_card_shows_and_its_line_count() {
        let mut n = Normalizer::default();
        let content = "- step\n\n".repeat(100_000);
        let markdown = json!({"plan": {"planId": "p", "content": content, "type": "markdown"}, "sessionUpdate": "plan_update"});
        let plan = &updates(&v2(&mut n, "t", markdown, now()))[0];
        let shown = crate::transcript::MAX_PLAN_ENTRIES;
        assert_eq!(plan["entries"].as_array().unwrap().len(), shown);
        assert_eq!(plan["total"], 100_000);
    }

    #[test]
    fn calls_and_terminals_keep_the_newest_256() {
        let mut n = Normalizer::default();
        let at = now();
        for i in 0..300 {
            let id = format!("c{i}");
            let call = json!({"toolCallId": id, "status": "in_progress", "content": [{"terminalId": id, "type": "terminal"}], "sessionUpdate": "tool_call_update"});
            v2(&mut n, "t", call, at);
            let output = json!({"terminalId": id, "output": {"data": b64("x")}, "sessionUpdate": "terminal_update"});
            v2(&mut n, "t", output, at);
        }
        assert_eq!((n.calls.len(), n.terminals.len()), (MAX_KEPT, MAX_KEPT));
        let newest = ("t".to_string(), "c299".to_string());
        assert!(n.calls.contains_key(&newest) && n.terminals.contains_key(&newest));
        assert!(!n.calls.contains_key(&("t".to_string(), "c0".to_string())));
    }

    #[test]
    fn the_cap_drops_finished_entries_before_a_live_one() {
        let mut n = Normalizer::default();
        let at = now();
        let call = json!({"toolCallId": "live", "status": "in_progress", "content": [{"terminalId": "live", "type": "terminal"}], "sessionUpdate": "tool_call_update"});
        v2(&mut n, "t", call, at);
        let output = json!({"terminalId": "live", "output": {"data": b64("x")}, "sessionUpdate": "terminal_update"});
        v2(&mut n, "t", output, at);
        let shared = json!({"terminalId": "shared", "output": {"data": b64("s")}, "sessionUpdate": "terminal_update"});
        v2(&mut n, "t", shared, at);
        for i in 0..300 {
            // An exited terminal no call showed yet, and a final call kept for a running terminal.
            let exited = json!({"terminalId": format!("x{i}"), "output": {"data": b64("x")}, "exitStatus": {"exitCode": 0, "signal": null}, "sessionUpdate": "terminal_update"});
            v2(&mut n, "t", exited, at);
            let done = json!({"toolCallId": format!("c{i}"), "status": "completed", "content": [{"terminalId": "shared", "type": "terminal"}], "sessionUpdate": "tool_call_update"});
            v2(&mut n, "t", done, at);
        }
        assert_eq!((n.calls.len(), n.terminals.len()), (MAX_KEPT, MAX_KEPT));
        let chunk = json!({"terminalId": "live", "data": b64("y"), "sessionUpdate": "terminal_output_chunk"});
        let out = updates(&v2(&mut n, "t", chunk, at + EMIT_EVERY));
        assert_eq!(out[0]["toolCallId"], "live");
        assert_eq!(out[0]["content"][0]["content"]["text"], "xy");
    }

    #[test]
    fn a_cleared_content_is_sent_empty() {
        let mut n = Normalizer::default();
        let at = now();
        let call = json!({"toolCallId": "c", "status": "in_progress", "content": [{"type": "content", "content": {"type": "text", "text": "old"}}], "sessionUpdate": "tool_call_update"});
        v2(&mut n, "t", call, at);
        let clear =
            json!({"toolCallId": "c", "content": null, "sessionUpdate": "tool_call_update"});
        assert_eq!(
            updates(&v2(&mut n, "t", clear, at)),
            [json!({"toolCallId": "c", "content": [], "sessionUpdate": "tool_call_update"})]
        );
    }

    fn terminal_text(output: &[u8], exit: Value) -> String {
        let mut n = Normalizer::default();
        let at = now();
        let call = json!({"toolCallId": "c", "content": [{"terminalId": "c", "type": "terminal"}], "sessionUpdate": "tool_call_update"});
        v2(&mut n, "t", call, at);
        let data = base64::engine::general_purpose::STANDARD.encode(output);
        let u = json!({"terminalId": "c", "output": {"data": data}, "exitStatus": exit, "sessionUpdate": "terminal_update"});
        let text = &updates(&v2(&mut n, "t", u, at))[0]["content"][0]["content"]["text"];
        text.as_str().unwrap().to_string()
    }

    #[test]
    fn terminal_text_drops_escape_sequences_and_carriage_returns() {
        let colored = b"\x1b[1;32mPASS\x1b[0m a\r\n\x1b]0;title\x0750%\r100%\n\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\\n";
        assert_eq!(terminal_text(colored, Value::Null), "PASS a\n100%\nlink\n");
    }

    #[test]
    fn plain_drops_every_escape_and_keeps_the_text_around_it() {
        for (raw, text) in [
            // `tput sgr0`, a charset choice.
            ("\x1b(Bok", "ok"),
            ("ok\x1b", "ok"),
            ("\x1b=keypad\x1b>", "keypad"),
            ("\x1b7saved\x1b8", "saved"),
            ("\x1bPq#0;1\x1b\\after", "after"),
            ("\x1b_apc\x07after", "after"),
            // A CSI cut by a control character keeps it and what follows.
            ("\x1b[31\nPASS", "\nPASS"),
            ("a\x1b\nb", "a\nb"),
            ("\x1b\x1b[1mbold", "bold"),
            // A CSI holds ASCII only: other text ends a cut one and stays.
            ("\x1b[31é ok", "é ok"),
        ] {
            assert_eq!(plain(raw), text, "{raw:?}");
        }
    }

    #[test]
    fn a_line_rewritten_by_carriage_returns_shows_its_last_text() {
        assert_eq!(
            terminal_text(b"10%\r20%\r50%\r100%\n", Value::Null),
            "100%\n"
        );
        assert_eq!(terminal_text(b"a\r\nb\r", Value::Null), "a\nb");
        assert_eq!(terminal_text(b"x\r\ry\r\n", Value::Null), "y\n");
    }

    #[test]
    fn a_cut_inside_a_character_drops_the_partial_character() {
        // "é" is two bytes: the cut keeps its last one.
        let mut output = "é".repeat(MAX_TERMINAL_BYTES / 2).into_bytes();
        output.push(b'!');
        let text = terminal_text(&output, Value::Null);
        assert!(!text.contains('\u{FFFD}'), "{:?}", &text[..8]);
        assert!(text.starts_with('é') && text.ends_with("é!"));
    }

    #[test]
    fn an_exit_by_signal_says_so() {
        let exit = json!({"exitCode": null, "signal": "SIGTERM"});
        assert_eq!(terminal_text(b"a\n", exit), "a\nkilled by SIGTERM");
        let exit = json!({"exitCode": 0, "signal": null});
        assert_eq!(terminal_text(b"a\n", exit), "a\n");
    }

    #[test]
    fn the_roots_replay_complete_releases_every_held_status() {
        let mut n = Normalizer::default();
        n.sent(
            "session/resume",
            &json!({"sessionId": "root", "cwd": "/w", "replayFrom": {"type": "start"}}),
        );
        let at = now();
        let call = |id: &str| json!({"toolCallId": id, "status": "completed", "content": [{"terminalId": id, "type": "terminal"}], "sessionUpdate": "tool_call_update"});
        let out = updates(&v2(&mut n, "root", call("a"), at));
        assert!(out[0].get("status").is_none(), "{out:?}");
        let child = "root:subagent:worker";
        v2(&mut n, child, call("b"), at);
        let done = json!({"sessionUpdate": "replay_complete"});
        // Codex writes every history frame, the children's too, before the
        // root's replay_complete, and the children's after it.
        let out = v2(&mut n, "root", done.clone(), at);
        assert_eq!(out.len(), 3);
        assert_eq!(
            updates(&out[..2]),
            [
                json!({"sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "completed", "content": []}),
                json!({"sessionUpdate": "tool_call_update", "toolCallId": "b", "status": "completed", "content": []}),
            ]
        );
        let Frame::Notification { params, .. } = &out[1] else {
            panic!()
        };
        assert_eq!(params["sessionId"], child);
        assert_eq!(
            v2(&mut n, child, done, at),
            [Frame::ReplayComplete {
                session_id: child.into()
            }]
        );
        // After the replay nothing is held.
        let live = updates(&v2(&mut n, "root", call("c"), at));
        assert_eq!(live[0]["status"], "completed");
    }

    #[test]
    fn a_resume_answer_ends_a_replay_cut_short() {
        let mut n = Normalizer::default();
        n.sent(
            "session/resume",
            &json!({"sessionId": "root", "cwd": "/w", "replayFrom": {"type": "start"}}),
        );
        let call = json!({"toolCallId": "a", "status": "failed", "content": [{"terminalId": "a", "type": "terminal"}], "sessionUpdate": "tool_call_update"});
        v2(&mut n, "root", call, now());
        let before = n.answer("session/resume", Some("root"), None);
        assert_eq!(updates(&before)[0]["status"], "failed");
    }

    #[test]
    fn outside_a_replay_no_status_is_held() {
        let mut n = Normalizer::default();
        n.sent(
            "session/resume",
            &reopen_params(Wire::V2, "root", "/w", false),
        );
        let call = json!({"toolCallId": "a", "status": "completed", "content": [{"terminalId": "a", "type": "terminal"}], "sessionUpdate": "tool_call_update"});
        let out = updates(&v2(&mut n, "root", call, now()));
        assert_eq!(out[0]["status"], "completed");
    }

    #[test]
    fn a_child_that_reuses_a_parent_id_is_its_own_call() {
        let mut n = Normalizer::default();
        let at = now();
        let call = json!({"toolCallId": "item-1", "status": "in_progress", "content": [{"terminalId": "item-1", "type": "terminal"}], "sessionUpdate": "tool_call_update"});
        let child = "thread-1:subagent:worker";
        assert_eq!(
            updates(&v2(&mut n, "thread-1", call.clone(), at))[0]["sessionUpdate"],
            "tool_call"
        );
        assert_eq!(
            updates(&v2(&mut n, child, call, at))[0]["sessionUpdate"],
            "tool_call"
        );
        let output = json!({"terminalId": "item-1", "output": {"data": b64("child\n")}, "sessionUpdate": "terminal_update"});
        let out = v2(&mut n, child, output, at);
        assert_eq!(out.len(), 1);
        let Frame::Notification { params, .. } = &out[0] else {
            panic!()
        };
        assert_eq!(params["sessionId"], child);
        assert_eq!(params["update"]["content"][0]["content"]["text"], "child\n");
    }

    #[test]
    fn a_permission_request_takes_the_v1_shape_with_title_and_description() {
        let mut n = Normalizer::default();
        let params = json!({"sessionId": "thread-1", "title": "Run command?", "description": "To list files", "subject": {"toolCall": {"toolCallId": "cmd-item-1", "title": "ls -la", "kind": "execute", "status": "pending", "rawInput": {"command": "ls -la", "cwd": "/workspace"}}, "type": "tool_call"},
            "options": [{"optionId": "allow_once", "name": "Yes, proceed", "kind": "allow_once"}, {"optionId": "decline", "name": "No, continue without running it", "kind": "reject_once"}]});
        let out = n.inbound(
            Frame::Request {
                id: json!(7),
                method: "session/request_permission".into(),
                params: params.clone(),
            },
            now(),
        );
        assert_eq!(
            out,
            [Frame::Request {
                id: json!(7),
                method: "session/request_permission".into(),
                params: json!({
                    "sessionId": "thread-1",
                    "_v2Title": "Run command?",
                    "_v2Description": "To list files",
                    "toolCall": params["subject"]["toolCall"],
                    "options": params["options"],
                }),
            }]
        );
        let other = Frame::Request {
            id: json!(8),
            method: "elicitation/create".into(),
            params: json!({"sessionId": "thread-1", "mode": "form"}),
        };
        assert_eq!(n.inbound(other.clone(), now()), [other]);
    }

    #[test]
    fn a_permission_request_never_brings_its_own_v2_keys() {
        let mut n = Normalizer::default();
        let mut ask = |params: Value| {
            let frame = Frame::Request {
                id: json!(1),
                method: "session/request_permission".into(),
                params,
            };
            let [Frame::Request { params, .. }] = &n.inbound(frame, now())[..] else {
                panic!()
            };
            params.clone()
        };
        let sent = ask(json!({"_v2Title": "Injected?", "_v2Description": "Injected why."}));
        assert_eq!(sent, json!({}));
        let sent = ask(json!({"_v2Title": "Injected?", "title": "Run command?"}));
        assert_eq!(sent, json!({"_v2Title": "Run command?"}));
    }

    fn idle(reason: &str) -> Value {
        json!({"state": "idle", "stopReason": reason, "background": []})
    }

    fn busy(state: &str) -> Value {
        json!({"state": state, "background": []})
    }

    #[test]
    fn running_then_answer_then_idle_ends() {
        let mut t = TurnTracker::new("s");
        t.sent();
        assert_eq!(t.state("s", &busy("running")), None);
        assert_eq!(t.answered(true, true), None);
        assert_eq!(
            t.state("s", &idle("end_turn")),
            Some(End::Idle(idle("end_turn")))
        );
    }

    #[test]
    fn a_local_command_answers_before_it_runs() {
        let mut t = TurnTracker::new("s");
        t.sent();
        assert_eq!(t.answered(true, true), None);
        assert_eq!(t.state("s", &busy("running")), None);
        assert!(t.state("s", &idle("end_turn")).is_some());
    }

    #[test]
    fn an_idle_from_before_the_prompt_is_not_the_end() {
        let mut t = TurnTracker::new("s");
        t.sent();
        assert_eq!(t.state("s", &idle("end_turn")), None);
        assert_eq!(t.answered(true, true), None);
        assert_eq!(t.state("s", &busy("running")), None);
        assert_eq!(
            t.state("s", &idle("max_tokens")),
            Some(End::Idle(idle("max_tokens")))
        );
    }

    #[test]
    fn a_turn_codex_ran_before_reading_the_prompt_does_not_end_a_local_command() {
        let mut t = TurnTracker::new("s");
        t.sent();
        assert_eq!(t.state("s", &busy("running")), None);
        assert_eq!(t.state("s", &idle("end_turn")), None);
        assert_eq!(
            t.answered(true, true),
            None,
            "that idle came before the answer"
        );
        assert_eq!(t.state("s", &busy("running")), None);
        assert_eq!(
            t.state("s", &idle("max_tokens")),
            Some(End::Idle(idle("max_tokens")))
        );
    }

    #[test]
    fn a_snapshot_idle_is_ignored() {
        let mut t = TurnTracker::new("s");
        t.sent();
        assert_eq!(t.answered(true, true), None);
        assert_eq!(t.state("s", &busy("idle")), None);
        assert_eq!(
            t.state("s", &json!({"state": "idle", "stopReason": null})),
            None
        );
        assert_eq!(t.state("s", &busy("running")), None);
        assert!(t.state("s", &idle("end_turn")).is_some());
    }

    #[test]
    fn an_error_answer_after_idle_fails_the_turn() {
        let mut t = TurnTracker::new("s");
        t.sent();
        assert_eq!(t.state("s", &busy("running")), None);
        assert_eq!(t.state("s", &idle("end_turn")), None, "the prompt waits");
        assert_eq!(t.answered(true, false), Some(End::PromptError));
    }

    #[test]
    fn an_error_answer_after_running_ends_at_the_turns_idle() {
        let mut t = TurnTracker::new("s");
        t.sent();
        assert_eq!(t.state("s", &busy("running")), None);
        assert_eq!(t.answered(true, false), None, "the turn's tail comes next");
        assert_eq!(t.state("s", &busy("running")), None);
        assert_eq!(t.state("s", &idle("cancelled")), Some(End::PromptError));
    }

    #[test]
    fn an_error_answer_before_any_running_ends_at_once() {
        let mut t = TurnTracker::new("s");
        t.sent();
        assert_eq!(t.answered(true, false), Some(End::PromptError));
    }

    #[test]
    fn a_steer_answered_while_running_then_idle_ends() {
        let mut t = TurnTracker::new("s");
        t.sent();
        t.state("s", &busy("running"));
        assert_eq!(t.answered(true, true), None);
        t.sent();
        assert_eq!(t.answered(false, true), None);
        assert!(t.state("s", &idle("end_turn")).is_some());
    }

    #[test]
    fn a_steer_that_lands_after_an_idle_waits_for_the_next() {
        let mut t = TurnTracker::new("s");
        t.sent();
        t.state("s", &busy("running"));
        t.answered(true, true);
        t.sent();
        assert_eq!(t.state("s", &idle("end_turn")), None, "the steer waits");
        assert_eq!(t.state("s", &busy("running")), None);
        assert_eq!(t.answered(false, true), None);
        assert!(t.state("s", &idle("end_turn")).is_some());
    }

    #[test]
    fn a_steer_error_does_not_end_the_turn() {
        let mut t = TurnTracker::new("s");
        t.sent();
        t.state("s", &busy("running"));
        t.answered(true, true);
        t.sent();
        assert_eq!(t.answered(false, false), None);
        assert!(t.state("s", &idle("end_turn")).is_some());
    }

    #[test]
    fn an_error_idle_ends_the_turn_with_its_error() {
        let mut t = TurnTracker::new("s");
        t.sent();
        t.state("s", &busy("running"));
        t.answered(true, true);
        let failed = json!({"error": {"code": -32000, "message": "Authentication required"}, "stopReason": "error", "background": [], "state": "idle"});
        assert_eq!(t.state("s", &failed), Some(End::Idle(failed.clone())));
    }

    #[test]
    fn a_childs_state_never_counts() {
        let mut t = TurnTracker::new("s");
        t.sent();
        t.answered(true, true);
        assert_eq!(t.state("s:subagent:w", &busy("running")), None);
        assert_eq!(t.state("s:subagent:w", &idle("end_turn")), None);
        t.state("s", &busy("running"));
        assert!(t.state("s", &idle("end_turn")).is_some());
    }

    #[test]
    fn after_cancel_the_first_idle_ends_with_a_prompt_waiting() {
        let mut t = TurnTracker::new("s");
        t.sent();
        t.state("s", &busy("running"));
        assert_eq!(t.cancel(), None);
        assert_eq!(
            t.state("s", &idle("cancelled")),
            Some(End::Idle(idle("cancelled")))
        );
    }

    #[test]
    fn nothing_before_the_first_prompt_counts() {
        let mut t = TurnTracker::new("s");
        assert_eq!(t.state("s", &busy("running")), None);
        assert_eq!(t.state("s", &idle("end_turn")), None);
        t.sent();
        assert_eq!(t.answered(true, true), None, "no idle since the prompt");
    }
}
