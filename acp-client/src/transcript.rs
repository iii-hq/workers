//! Maps one turn's ACP `session/update`s to the transcript writes the harness
//! expects, in the order they must land: a call, then its result, then what
//! the agent says next.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::media::{blank_images, not_shown, unresolved};
use crate::permission::single_line;
use crate::quoted::as_written;
use crate::wire::{MAX_TERMINAL_BYTES, shown};

/// Tool results are capped like iii's own.
pub const MAX_RESULT_BYTES: usize = 256 * 1024;
const TRUNCATED: &str = "\n… [truncated]";
const NO_RESULT: &str = "The agent did not report a result for this call.";
const WAITING: &str = "Waiting for the person's answer.";
const ASK: &str = "harness::ask";
/// The most one written message carries with its pictures' base64 inline:
/// the write and the `session::on-message-updated` event that follows it
/// each go as one frame (16 MiB, and Android's socket closes past 16 MiB
/// queued). Its text and other blocks count first, as JSON; a picture
/// gets its bytes inline only while they fit in what is left.
const INLINE_BUDGET: usize = 12 * 1024 * 1024;
const PLAN: &str = "agent::plan";
pub const MAX_PLAN_ENTRIES: usize = 50;
pub const MAX_PLAN_ENTRY_CHARS: usize = 200;
/// A hook's reason or config details follow the title; the question notice's 120 would cut them.
const MAX_AGENT_NOTICE_CHARS: usize = 300;

/// session-manager's `StopReason`, as it goes on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    End,
    Length,
    FunctionCall,
    Aborted,
    Error,
}

/// ACP's `stopReason`; one the worker does not know ends the turn normally.
pub fn stop_reason(acp: Option<&str>) -> StopReason {
    match acp {
        Some("max_tokens" | "max_turn_requests") => StopReason::Length,
        Some("refusal") => StopReason::Error,
        Some("cancelled") => StopReason::Aborted,
        _ => StopReason::End,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Write {
    /// Append the assistant message, streaming.
    OpenAssistant {
        entry_id: String,
        content: Vec<Value>,
    },
    /// The message's full content so far; the writer coalesces these.
    Stream {
        entry_id: String,
        content: Vec<Value>,
    },
    CloseAssistant {
        entry_id: String,
        content: Vec<Value>,
        stop_reason: StopReason,
    },
    AppendResult {
        entry_id: String,
        call_id: String,
        function_id: String,
        content: Vec<Value>,
        details: Value,
        is_error: bool,
    },
    /// Replace a written result's content; the writer coalesces these.
    UpdateResult {
        entry_id: String,
        content: Vec<Value>,
    },
    /// A custom entry of type `notice`.
    Notice { entry_id: String, data: Value },
    /// A closed message's full content again, its stop reason kept: a call
    /// in it changed while it runs. The writer coalesces these with the
    /// streams.
    Rewrite {
        entry_id: String,
        content: Vec<Value>,
        stop_reason: StopReason,
    },
    /// Append a user message: the task a sub-agent was given, or a message
    /// the person sent into the running turn.
    User {
        entry_id: String,
        content: Vec<Value>,
    },
}

pub enum End {
    Stop(StopReason),
    Error(String),
}

struct Message {
    entry_id: String,
    blocks: Vec<Value>,
    /// Calls in this message; the first result closes it, so none has one yet.
    calls: Vec<String>,
}

struct Call {
    id: String,
    function_id: String,
    done: bool,
    /// `finish` leaves it without a result: a sub-agent's card, whose child
    /// may outlive the turn.
    detached: bool,
    /// The latest `content` and `rawOutput` the agent gave: a
    /// `tool_call_update` replaces only the fields it carries, so the result
    /// is built from these.
    content: Option<Value>,
    raw_output: Option<Value>,
    /// The raw output a v1 agent gave only in `_meta.terminal_output` (Zed's
    /// convention, pi-acp's shell), its last `MAX_TERMINAL_BYTES`. Kept past
    /// the result until `_meta.terminal_exit`: a replay sends it after.
    terminal: Option<String>,
    exited: bool,
    /// Its result is its raw output or `(no output)`, not text of its own:
    /// the text a later update brings takes its place (a replay sends it so).
    fallback: bool,
}

pub struct Mapper {
    turn_id: String,
    n: u64,
    open: Option<Message>,
    calls: Vec<Call>,
    /// This turn's plan call id and the plan text last given to the writer.
    plan: Option<(String, String)>,
    /// The text of the last message the agent wrote text in, by its `n`.
    reply: (u64, String),
    /// Closed messages that hold a call with no result yet, kept so that
    /// call's block can still change, with the stop reason they closed with.
    held: Vec<(Message, StopReason)>,
    /// The text of the last text block written so far.
    last_text: String,
    /// The bytes of the pictures parked this turn, by attachment id, while
    /// a message or a call that holds them can still be written: their
    /// blocks go without them until then (see [`Mapper::picture`]).
    images: HashMap<String, String>,
    /// The attachment ids of the pictures written in a message or a result.
    written: HashSet<String>,
    /// The agent's notices so far, only to keep their entry ids unique.
    notices: u32,
    /// The last one with its tone, until something else is written: the
    /// same one right after it is left out.
    noticed: Option<(&'static str, String)>,
    /// The agent's compactions by id: the error it gave, and whether the
    /// notice of its end is written.
    compactions: HashMap<String, (Option<String>, bool)>,
}

impl Mapper {
    pub fn new(turn_id: &str) -> Mapper {
        Mapper {
            turn_id: turn_id.to_string(),
            n: 0,
            open: None,
            calls: Vec::new(),
            plan: None,
            reply: (0, String::new()),
            held: Vec::new(),
            last_text: String::new(),
            images: HashMap::new(),
            written: HashSet::new(),
            notices: 0,
            noticed: None,
            compactions: HashMap::new(),
        }
    }

    /// The agent's reply: the text of the last message it wrote text in,
    /// never an error the worker added to it.
    pub fn reply(&self) -> &str {
        &self.reply.1
    }

    /// The text of the last text block written so far.
    pub fn last_text(&self) -> &str {
        &self.last_text
    }

    /// A new run of the same child starts with no text of its own yet.
    pub fn forget_text(&mut self) {
        self.last_text.clear();
        self.forget_notice();
    }

    /// Something came between: the same notice again says something new.
    pub(crate) fn forget_notice(&mut self) {
        self.noticed = None;
    }

    /// The turn id its entry ids carry.
    pub fn id(&self) -> &str {
        &self.turn_id
    }

    /// A message is open, so the next text goes on in it.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Closes the open message, if any, and leaves its calls running.
    pub fn close_open(&mut self) -> Vec<Write> {
        let calls = self.open.as_ref().is_some_and(|m| !m.calls.is_empty());
        let reason = if calls {
            StopReason::FunctionCall
        } else {
            StopReason::End
        };
        self.close(reason).into_iter().collect()
    }

    /// A call `finish` leaves without a result, written in the open message
    /// like any call: a sub-agent's card. Its result comes from `settle`.
    pub fn attach(&mut self, id: &str, function_id: &str, arguments: Value) -> Vec<Write> {
        let write = self.add_call(id, function_id.into(), arguments);
        if let Some(call) = self.calls.last_mut() {
            call.detached = true;
        }
        vec![write]
    }

    /// The result of `id`, when this mapper holds that call without one.
    pub fn settle(&mut self, id: &str, content: Vec<Value>, is_error: bool) -> Option<Vec<Write>> {
        let held = self.calls.iter().any(|c| c.id == id && !c.done);
        held.then(|| self.result(id, content, Value::Null, is_error))
    }

    /// Replaces the arguments of the call `id`, while its message is open or
    /// held; `None` when this mapper holds neither.
    pub fn arguments(&mut self, id: &str, arguments: Value) -> Option<Vec<Write>> {
        self.rewrite_call(id, |block| set(&mut block["arguments"], arguments))
    }

    /// The entry the result of the call `id` has, or will have.
    pub fn result_entry(&self, id: &str) -> String {
        result_id(&self.turn_id, id)
    }

    /// This mapper wrote the call `id`.
    pub fn has_call(&self, id: &str) -> bool {
        self.calls.iter().any(|c| c.id == id)
    }

    /// This mapper wrote the call `update` is about.
    pub fn has_call_of(&self, update: &Value) -> bool {
        let id = update.get("toolCallId").and_then(Value::as_str);
        id.is_some_and(|id| self.has_call(id))
    }

    /// A call still runs that `finish` would end with an error.
    pub fn has_running(&self) -> bool {
        self.calls.iter().any(|c| !c.done && !c.detached)
    }

    /// One `session/update`'s `update` as the agent sent it. Kinds that are
    /// not transcript write nothing. Its pictures are never written as
    /// pictures: only [`crate::media::Pictures::prepare`] makes one safe to
    /// write (checked, capped and parked), whatever keys the agent put on
    /// it. Each is the line [`unresolved`] gives instead, in the message or
    /// the tool's result.
    pub fn update(&mut self, update: &Value) -> Vec<Write> {
        self.apply(update, false)
    }

    /// One `update` that [`crate::media::Pictures::prepare`] resolved: its
    /// pictures are written where they came.
    pub fn update_prepared(&mut self, update: &Value) -> Vec<Write> {
        self.apply(update, true)
    }

    /// A write of this mapper holds the parked picture `id`: one that none
    /// holds (a tool's snapshot a later one replaced, a call that ended
    /// without its result) can be deleted.
    pub fn wrote_picture(&self, id: &str) -> bool {
        self.written.contains(id)
    }

    /// `update` is a `tool_call` or `tool_call_update` of a call that has
    /// its result already: none of its pictures is written.
    pub fn settled(&self, update: &Value) -> bool {
        let kind = update.get("sessionUpdate").and_then(Value::as_str);
        matches!(kind, Some("tool_call" | "tool_call_update"))
            && update["toolCallId"]
                .as_str()
                .is_some_and(|id| self.calls.iter().any(|c| c.id == id && c.done))
    }

    fn apply(&mut self, update: &Value, prepared: bool) -> Vec<Write> {
        let kind = update.get("sessionUpdate").and_then(Value::as_str);
        let writes = self.write(kind, update, prepared);
        if kind != Some("notice") && !writes.is_empty() {
            self.forget_notice();
        }
        writes
    }

    fn write(&mut self, kind: Option<&str>, update: &Value, prepared: bool) -> Vec<Write> {
        match kind {
            Some("agent_message_chunk") if !prepared && update["content"]["type"] != "text" => {
                match unresolved(&update["content"]) {
                    Some(line) => self.chunk(&json!({"content": {"text": line}}), "text"),
                    None => vec![],
                }
            }
            Some("agent_message_chunk") if update["content"]["type"] == "image" => {
                self.picture(update["content"].clone())
            }
            Some("agent_message_chunk") => self.chunk(update, "text"),
            Some("agent_thought_chunk") => self.chunk(update, "thinking"),
            Some("tool_call" | "tool_call_update") => self.tool_call(update, prepared),
            Some("plan") => self.plan(update),
            Some("notice") => self.agent_notice(update),
            Some("compaction_update") => self.compaction(update),
            _ => vec![],
        }
    }

    /// The question card: a `harness::ask` call and, at once, its result.
    pub fn card(&mut self, question_id: &str, arguments: Value, details: Value) -> Vec<Write> {
        self.forget_notice();
        let mut out = vec![self.add_call(question_id, ASK.into(), arguments)];
        out.extend(self.result(question_id, vec![text(WAITING)], details, false));
        out
    }

    /// No text, thought, call or card was written this turn.
    pub fn wrote_nothing(&self) -> bool {
        self.n == 0
    }

    /// How many notices the agent sent and how many compactions wrote a line
    /// so far, the compactions taken over included: only a growth says that
    /// the agent said something.
    pub fn said(&self) -> usize {
        self.notices as usize + self.compactions_told()
    }

    /// How many compactions have their notice.
    pub(crate) fn compactions_told(&self) -> usize {
        let told = self.compactions.values().filter(|(_, written)| *written);
        told.count()
    }

    /// The compaction the person asked for ended, by the agent's answer:
    /// `Err` has its reason, empty for none. Its notice, unless one came
    /// since there were `told`. One the agent began to report is this one,
    /// so its end writes nothing more.
    pub(crate) fn compacted(&mut self, told: usize, end: Result<(), String>) -> Vec<Write> {
        if self.compactions_told() > told {
            return vec![];
        }
        for (_, written) in self.compactions.values_mut() {
            *written = true;
        }
        const ASKED: &str = "asked";
        let status = if end.is_ok() { "completed" } else { "failed" };
        let writes = self.compaction(&json!({
            "compactionId": ASKED, "status": status, "error": end.err(),
        }));
        // The next one the person asks for is another.
        self.compactions.remove(ASKED);
        writes
    }

    /// A compaction is the session's, not the turn's: the mapper that takes
    /// over from `other` goes on with what it knew.
    pub(crate) fn take_compactions(&mut self, other: &mut Mapper) {
        self.compactions.extend(other.compactions.drain());
    }

    /// A `compaction_update`. A notice cannot change once written, so a
    /// compaction gets one when it ends, completed or failed, and no more.
    fn compaction(&mut self, update: &Value) -> Vec<Write> {
        let Some(id) = update["compactionId"].as_str() else {
            return vec![];
        };
        let (error, written) = self.compactions.entry(id.to_string()).or_default();
        // Each field is a patch: `null` clears it, a missing key keeps it.
        match update.get("error") {
            Some(Value::Null) => *error = None,
            Some(Value::String(text)) if !text.trim().is_empty() => {
                *error = Some(text.trim().trim_end_matches('.').to_string());
            }
            _ => {}
        }
        let (message, tone) = match (update["status"].as_str(), error) {
            _ if *written => return vec![],
            (Some("completed"), _) => ("The agent compacted the conversation.".to_string(), "info"),
            (Some("failed"), Some(error)) => (
                format!("The agent could not compact the conversation: {error}."),
                "warn",
            ),
            (Some("failed"), None) => (
                "The agent could not compact the conversation.".to_string(),
                "warn",
            ),
            _ => return vec![],
        };
        *written = true;
        let message = single_line(&message, MAX_AGENT_NOTICE_CHARS);
        let data = json!({"reason": "compaction", "message": message, "tone": tone});
        self.notice(&format!("compaction_{}", sanitize(id)), data)
    }

    /// A `notice` the agent sent: its title and description as one line,
    /// unless the line before it says the same.
    fn agent_notice(&mut self, update: &Value) -> Vec<Write> {
        let parts: Vec<&str> = ["title", "description"]
            .iter()
            .filter_map(|k| update[k].as_str().filter(|s| !s.is_empty()))
            .collect();
        let said = parts.join(": ");
        let message = single_line(&said, MAX_AGENT_NOTICE_CHARS);
        if message.is_empty() {
            return vec![];
        }
        let tone = match update["severity"].as_str() {
            Some("info") => "info",
            Some("error") => "error",
            _ => "warn",
        };
        self.notices += 1;
        let said = Some((tone, said));
        if self.noticed == said {
            return vec![];
        }
        let data = json!({"reason": "agent_notice", "message": message, "tone": tone});
        let writes = self.notice(&format!("agent_notice_{}", self.notices), data);
        self.noticed = said;
        writes
    }

    pub fn notice(&mut self, suffix: &str, data: Value) -> Vec<Write> {
        self.forget_notice();
        vec![Write::Notice {
            entry_id: format!("e_{}_{suffix}", self.turn_id),
            data,
        }]
    }

    pub fn finish(&mut self, end: End) -> Vec<Write> {
        let mut out = Vec::new();
        match end {
            End::Stop(reason) => out.extend(self.close(reason)),
            End::Error(message) => {
                out.push(self.edit(|m| m.blocks.push(text(&message))));
                out.extend(self.close(StopReason::Error));
            }
        }
        let pending: Vec<(String, String)> = self
            .calls
            .iter()
            .filter(|c| !c.done && !c.detached)
            .map(|c| {
                let output = c.terminal.as_deref().map(shown).unwrap_or_default();
                let line = match output.trim_end() {
                    "" => NO_RESULT.to_string(),
                    output => format!("{output}\n\n{NO_RESULT}"),
                };
                (c.id.clone(), cap(line))
            })
            .collect();
        for (id, line) in pending {
            out.extend(self.result(&id, vec![text(&line)], Value::Null, true));
        }
        out
    }

    fn chunk(&mut self, update: &Value, kind: &str) -> Vec<Write> {
        let Some(chunk) = update.pointer("/content/text").and_then(Value::as_str) else {
            return vec![];
        };
        let mut out = Vec::new();
        if self.open.as_ref().is_some_and(|m| !m.calls.is_empty()) {
            out.extend(self.close(StopReason::FunctionCall));
        }
        let last = self.open.as_ref().and_then(|m| m.blocks.last());
        let before = last.filter(|b| b["type"] == kind);
        let before = before.and_then(|b| b["text"].as_str()).unwrap_or_default();
        let chunk = as_written(before, chunk);
        let chunk = chunk.as_ref();
        if kind == "text" {
            let last = self.open.as_ref().and_then(|m| m.blocks.last());
            if !last.is_some_and(|b| b["type"] == kind) {
                self.last_text.clear();
            }
            self.last_text.push_str(chunk);
        }
        out.push(self.edit(|m| match m.blocks.last_mut() {
            Some(last) if last["type"] == kind => {
                if let Some(Value::String(s)) = last.get_mut("text") {
                    s.push_str(chunk);
                }
            }
            _ => m.blocks.push(json!({"type": kind, "text": chunk})),
        }));
        if kind == "text" {
            if self.reply.0 != self.n {
                self.reply = (self.n, String::new());
            }
            self.reply.1.push_str(chunk);
        }
        out
    }

    /// A picture of the agent's message, at its place between the text
    /// chunks. A parked one goes with empty `data` while its message streams
    /// (a reader fetches it by `attachment_id`, as with
    /// `include_image_data: false`), so each streamed write stays small; the
    /// close writes its bytes inline.
    ///
    /// One that couldn't be parked streams with its bytes, so it counts
    /// against the message's [`INLINE_BUDGET`] at once, with what the
    /// message holds so far: past it, it is the line
    /// `[image: <type>, not shown]`.
    fn picture(&mut self, mut block: Value) -> Vec<Write> {
        let mut out = Vec::new();
        if self.open.as_ref().is_some_and(|m| !m.calls.is_empty()) {
            out.extend(self.close(StopReason::FunctionCall));
        }
        self.stash(&mut block);
        let unparked = block["attachment_id"].as_str().is_none();
        let streamed = self.open.as_ref().map_or(0, |m| written_len(&m.blocks));
        if unparked && inline_len(std::slice::from_ref(&block)) + streamed > INLINE_BUDGET {
            let line = not_shown(block["mime"].as_str().unwrap_or("image"));
            out.extend(self.chunk(&json!({"content": {"text": line}}), "text"));
            return out;
        }
        if let Some(id) = block["attachment_id"].as_str() {
            self.written.insert(id.to_string());
        }
        out.push(self.edit(|m| m.blocks.push(block)));
        out
    }

    /// Keeps a parked picture's bytes aside and blanks them in `block`.
    fn stash(&mut self, block: &mut Value) {
        let Some(id) = block["attachment_id"].as_str().map(str::to_string) else {
            return;
        };
        if let Some(Value::String(data)) = block.get_mut("data")
            && !data.is_empty()
        {
            self.images.insert(id, std::mem::take(data));
        }
    }

    /// `blocks` with their pictures' bytes inline within [`INLINE_BUDGET`],
    /// so the written message stays under the engine's frame. The other
    /// blocks count first. A picture with its bytes and no `attachment_id`
    /// (it couldn't be parked) comes next, since nothing else can read it,
    /// and past the budget is the line `[image: <type>, not shown]`; a
    /// parked one then gets its stashed bytes back while they fit, else
    /// keeps empty `data` and is read by its `attachment_id`.
    fn filled(&self, blocks: &[Value]) -> Vec<Value> {
        if !blocks.iter().any(|block| block["type"] == "image") {
            return blocks.to_vec();
        }
        let mut inline: usize = blocks
            .iter()
            .filter(|block| block["type"] != "image")
            .map(json_len)
            .sum();
        let mut blocks: Vec<Value> = blocks
            .iter()
            .map(|block| {
                let unparked = block["attachment_id"].as_str().is_none();
                let len = inline_len(std::slice::from_ref(block));
                if !unparked || len == 0 {
                    return block.clone();
                }
                if inline + len > INLINE_BUDGET {
                    return text(&not_shown(block["mime"].as_str().unwrap_or("image")));
                }
                inline += len;
                block.clone()
            })
            .collect();
        for block in &mut blocks {
            if block["type"] != "image" {
                continue;
            }
            let Some(id) = block["attachment_id"].as_str() else {
                continue;
            };
            let data = match block["data"].as_str() {
                Some(data) if !data.is_empty() => Some(data.to_string()),
                _ => self.images.get(id).cloned(),
            };
            block["data"] = match data {
                Some(data) if inline + data.len() <= INLINE_BUDGET => {
                    inline += data.len();
                    json!(data)
                }
                _ => json!(""),
            };
        }
        blocks
    }

    /// Forgets the stashed bytes of the pictures in `blocks`: nothing
    /// writes them again.
    fn release(&mut self, blocks: &[Value]) {
        for block in blocks {
            if let Some(id) = block["attachment_id"].as_str() {
                self.images.remove(id);
            }
        }
    }

    /// `tool_call` and `tool_call_update` alike: an id not seen yet is a new
    /// call, a known one is merged, and a final status adds its result. The
    /// content of an update while the call runs goes in the call's
    /// `progress` argument, so its card shows it before the result.
    fn tool_call(&mut self, update: &Value, prepared: bool) -> Vec<Write> {
        let Some(id) = update.get("toolCallId").and_then(Value::as_str) else {
            return vec![];
        };
        let mut out = Vec::new();
        if !self.calls.iter().any(|c| c.id == id) {
            let kind = update
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("other");
            let mut arguments = json!({
                "title": update.get("title").and_then(Value::as_str).unwrap_or_default(),
                "kind": kind,
            });
            if let Some(locations) = present(update, "locations") {
                arguments["locations"] = locations.clone();
            }
            if let Some(input) = present(update, "rawInput") {
                arguments["input"] = input.clone();
            }
            out.push(self.add_call(id, format!("agent::{kind}"), arguments));
        } else {
            // An agent may announce a call before it knows what it is for:
            // its kind and the files it touches come later too. Its result
            // names its kind, so one that ended keeps the kind it has.
            let running = self.calls.iter_mut().find(|c| c.id == id && !c.done);
            let kind = present(update, "kind").filter(|_| running.is_some());
            let function_id = kind
                .and_then(Value::as_str)
                .map(|kind| format!("agent::{kind}"));
            if let Some(function_id) = &function_id
                && let Some(call) = running
            {
                call.function_id = function_id.clone();
            }
            let writes = self.rewrite_call(id, |block| {
                let mut changed = false;
                if let Some(function_id) = function_id {
                    changed |= set(&mut block["function_id"], json!(function_id));
                }
                for (value, argument) in [
                    (present(update, "title"), "title"),
                    (kind, "kind"),
                    (present(update, "locations"), "locations"),
                    (present(update, "rawInput"), "input"),
                ] {
                    if let Some(value) = value {
                        changed |= set(&mut block["arguments"][argument], value.clone());
                    }
                }
                changed
            });
            out.extend(writes.into_iter().flatten());
        }
        let Some(at) = self.calls.iter().position(|c| c.id == id) else {
            return out;
        };
        let done = self.calls[at].done;
        if let Some(content) = present(update, "content").filter(|_| !done) {
            let mut content = content.clone();
            let is_image =
                |item: &Value| item["type"] == "content" && item["content"]["type"] == "image";
            if let Some(items) = content.as_array_mut() {
                if !prepared {
                    for item in items.iter_mut().filter(|item| is_image(item)) {
                        let line = unresolved(&item["content"]).unwrap_or_default();
                        item["content"] = json!({"type": "text", "text": line});
                    }
                }
                for item in items.iter_mut().filter(|item| is_image(item)) {
                    self.stash(&mut item["content"]);
                }
            }
            // A snapshot replaces the last: the bytes of a picture it drops
            // go, since nothing writes them.
            let current = picture_ids(Some(&content));
            let replaced = self.calls[at].content.replace(content);
            for id in picture_ids(replaced.as_ref()) {
                if !current.contains(&id) {
                    self.images.remove(&id);
                }
            }
        }
        let call = &mut self.calls[at];
        if let Some(raw) = present(update, "rawOutput").filter(|_| !call.done) {
            call.raw_output = Some(raw.clone());
        }
        let meta = update.get("_meta");
        let data = meta
            .and_then(|m| m.pointer("/terminal_output/data"))
            .and_then(Value::as_str);
        if !call.done && (data.is_some() || meta.is_some_and(|m| m.get("terminal_info").is_some()))
        {
            call.terminal.get_or_insert_default();
        }
        if let (Some(data), Some(output)) = (data, &mut call.terminal) {
            // shortcut: pi-acp resends pi's whole window on each update once pi
            // cuts its output (2000 lines or 50 KB), so the 64 KiB tail can repeat
            // earlier windows several times; upgrade when pi-acp sends only the new part.
            output.push_str(data);
            if output.len() > MAX_TERMINAL_BYTES {
                let cut = output.ceil_char_boundary(output.len() - MAX_TERMINAL_BYTES);
                output.drain(..cut);
            }
        }
        call.exited |= meta.is_some_and(|m| m.get("terminal_exit").is_some());
        if call.done && call.fallback {
            // A replay gives a call's final status first and its text or output after.
            let lines = present(update, "content").map(content_lines);
            let output = call.terminal.as_deref().filter(|_| data.is_some());
            let late = match (lines, output.map(shown)) {
                (Some(lines), _) if any_text(&lines) => Some(lines.join("\n")),
                (_, output) => output.filter(|output| !output.is_empty()),
            };
            if let Some(late) = late {
                call.fallback = false;
                out.push(Write::UpdateResult {
                    entry_id: result_id(&self.turn_id, id),
                    content: vec![text(&cap(late))],
                });
            }
        }
        if call.done && call.exited {
            call.terminal = None;
        }
        match update.get("status").and_then(Value::as_str) {
            Some(status @ ("completed" | "failed")) if !done => {
                let content = self.result_content(at);
                out.extend(self.result(id, content, Value::Null, status == "failed"));
            }
            _ if !call.done => {
                let lines = present(update, "content").map(content_lines);
                let progress = match (lines, &call.terminal) {
                    (Some(lines), _) if any_text(&lines) => Some(lines.join("\n")),
                    // Content with no text must not blank the output already shown.
                    (lines, Some(output))
                        if (data.is_some() || lines.is_some())
                            && !has_text(call.content.as_ref()) =>
                    {
                        Some(shown(output))
                    }
                    (lines, _) => lines.map(|lines| lines.join("\n")),
                };
                if let Some(progress) = progress {
                    let progress = json!(cap(progress));
                    let writes = self.rewrite_call(id, |block| {
                        set(&mut block["arguments"]["progress"], progress)
                    });
                    out.extend(writes.into_iter().flatten());
                }
            }
            _ => {}
        }
        out
    }

    /// The result of the call at `at`: its text content (else its raw
    /// output as JSON, without the base64 of any picture), then each picture
    /// of its content as an `image` block, bytes inline.
    fn result_content(&mut self, at: usize) -> Vec<Value> {
        let call = &self.calls[at];
        let images: Vec<Value> = call
            .content
            .iter()
            .flat_map(|c| c.as_array().into_iter().flatten())
            .filter(|item| item["type"] == "content" && item["content"]["type"] == "image")
            .map(|item| item["content"].clone())
            .collect();
        let mut raw = call.raw_output.clone();
        if let Some(raw) = &mut raw {
            let known: Vec<&str> = images
                .iter()
                .filter_map(|block| match block["data"].as_str() {
                    Some(data) if !data.is_empty() => Some(data),
                    _ => block["attachment_id"]
                        .as_str()
                        .and_then(|id| self.images.get(id))
                        .map(String::as_str),
                })
                .collect();
            blank_images(raw, &known);
        }
        let merged = json!({"content": call.content, "rawOutput": raw});
        let terminal = call.terminal.as_deref().map(shown);
        let own =
            has_text(call.content.as_ref()) || terminal.as_ref().is_some_and(|t| !t.is_empty());
        self.calls[at].fallback = !own && images.is_empty();
        let mut content: Vec<Value> = result_text(&merged, terminal, !images.is_empty())
            .map(|t| text(&cap(t)))
            .into_iter()
            .collect();
        content.extend(images);
        let content = self.filled(&content);
        self.release(&content);
        let ids = content.iter().filter_map(|b| b["attachment_id"].as_str());
        self.written.extend(ids.map(str::to_string));
        content
    }

    /// Changes the block of the call `id` where it is: in the open message,
    /// streamed; in a held one, rewritten whole. `change` says whether it
    /// changed anything. `None` when neither holds the call.
    fn rewrite_call(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut Value) -> bool,
    ) -> Option<Vec<Write>> {
        let is_call = |b: &Value| b["type"] == "function_call" && b["id"] == id;
        if let Some(m) = &mut self.open
            && let Some(block) = m.blocks.iter_mut().find(|b| is_call(b))
        {
            return Some(match change(block) {
                true => vec![self.stream()],
                false => vec![],
            });
        }
        for (m, stop_reason) in &mut self.held {
            if let Some(block) = m.blocks.iter_mut().find(|b| is_call(b)) {
                if !change(block) {
                    return Some(vec![]);
                }
                let (entry_id, blocks, stop_reason) =
                    (m.entry_id.clone(), m.blocks.clone(), *stop_reason);
                return Some(vec![Write::Rewrite {
                    entry_id,
                    content: self.filled(&blocks),
                    stop_reason,
                }]);
            }
        }
        None
    }

    /// One call per turn whose result is rewritten as the plan changes. Its id
    /// is unique in the session, since the ADE matches calls by id across the
    /// conversation, and skips an agent call of this turn that took it.
    fn plan(&mut self, update: &Value) -> Vec<Write> {
        let entries = update
            .get("entries")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        // A long markdown plan comes with only the entries the card shows, and its count.
        let t = plan_text(entries, update["total"].as_u64().unwrap_or(0) as usize);
        match &mut self.plan {
            Some((_, last)) if *last == t => vec![],
            Some((id, last)) => {
                *last = t;
                vec![Write::UpdateResult {
                    entry_id: result_id(&self.turn_id, id),
                    content: vec![text(last)],
                }]
            }
            None if entries.is_empty() => vec![],
            None => {
                let base = format!("plan_{}", self.turn_id);
                let id = (1..)
                    .map(|n| match n {
                        1 => base.clone(),
                        n => format!("{base}_{n}"),
                    })
                    .find(|id| !self.calls.iter().any(|c| c.id == *id))
                    .expect("an unbounded range has a free id");
                let arguments = json!({"title": "Plan", "kind": "plan"});
                let mut out = vec![self.add_call(&id, PLAN.into(), arguments)];
                out.extend(self.result(&id, vec![text(&t)], Value::Null, false));
                self.plan = Some((id, t));
                out
            }
        }
    }

    fn add_call(&mut self, id: &str, function_id: String, arguments: Value) -> Write {
        let block = json!({"type": "function_call", "id": id, "function_id": function_id, "arguments": arguments});
        self.calls.push(Call {
            id: id.to_string(),
            function_id,
            done: false,
            detached: false,
            content: None,
            raw_output: None,
            terminal: None,
            exited: false,
            fallback: false,
        });
        self.edit(|m| {
            m.blocks.push(block);
            m.calls.push(id.to_string());
        })
    }

    /// A call's result, once: closes the message that holds the call first.
    fn result(
        &mut self,
        id: &str,
        content: Vec<Value>,
        details: Value,
        is_error: bool,
    ) -> Vec<Write> {
        let Some(call) = self.calls.iter_mut().find(|c| c.id == id && !c.done) else {
            return vec![];
        };
        call.done = true;
        // Read already: a settled call's output is not kept for the mapper's life.
        let content_kept = call.content.take();
        call.raw_output = None;
        if call.exited {
            call.terminal = None;
        }
        let function_id = call.function_id.clone();
        // Nor are its pictures' bytes: `content` was built from them, or
        // `finish` settles the call without them.
        for id in picture_ids(content_kept.as_ref()) {
            self.images.remove(&id);
        }
        let calls = &self.calls;
        let (held, done): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|(m, _)| m.calls.iter().any(|id| running(calls, id)));
        self.held = held;
        for (m, _) in done {
            self.release(&m.blocks);
        }
        let mut out = Vec::new();
        if self
            .open
            .as_ref()
            .is_some_and(|m| m.calls.iter().any(|c| c == id))
        {
            out.extend(self.close(StopReason::FunctionCall));
        }
        out.push(Write::AppendResult {
            entry_id: result_id(&self.turn_id, id),
            call_id: id.to_string(),
            function_id,
            content,
            details,
            is_error,
        });
        out
    }

    /// Changes the open message, opening one first when none is, and returns
    /// the write that carries its content so far.
    fn edit(&mut self, change: impl FnOnce(&mut Message)) -> Write {
        let opening = self.open.is_none();
        let message = self.open.get_or_insert_with(|| {
            self.n += 1;
            Message {
                entry_id: format!("e_{}_{}_assistant", self.turn_id, self.n),
                blocks: Vec::new(),
                calls: Vec::new(),
            }
        });
        change(message);
        if opening {
            Write::OpenAssistant {
                entry_id: message.entry_id.clone(),
                content: message.blocks.clone(),
            }
        } else {
            self.stream()
        }
    }

    fn stream(&self) -> Write {
        let m = self.open.as_ref().expect("a message is open");
        Write::Stream {
            entry_id: m.entry_id.clone(),
            content: m.blocks.clone(),
        }
    }

    /// A message that still holds a running call is kept, so the call's
    /// block can change after the close.
    fn close(&mut self, stop_reason: StopReason) -> Option<Write> {
        let m = self.open.take()?;
        let content = self.filled(&m.blocks);
        if !m.calls.iter().any(|id| running(&self.calls, id)) {
            self.release(&m.blocks);
            return Some(Write::CloseAssistant {
                entry_id: m.entry_id,
                content,
                stop_reason,
            });
        }
        let write = Write::CloseAssistant {
            entry_id: m.entry_id.clone(),
            content,
            stop_reason,
        };
        self.held.push((m, stop_reason));
        Some(write)
    }
}

/// The base64 the pictures of `blocks` carry inline.
fn inline_len(blocks: &[Value]) -> usize {
    blocks
        .iter()
        .filter(|block| block["type"] == "image")
        .filter_map(|block| block["data"].as_str())
        .map(str::len)
        .sum()
}

/// What `blocks` weigh in a written message: the pictures' inline base64,
/// and every other block as JSON.
fn written_len(blocks: &[Value]) -> usize {
    let others: usize = blocks
        .iter()
        .filter(|block| block["type"] != "image")
        .map(json_len)
        .sum();
    others + inline_len(blocks)
}

/// The length of `value` as JSON, counted without writing it out.
fn json_len(value: &Value) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // Writing to a counter cannot fail.
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

/// The attachment ids of the pictures in a tool call's `content`.
fn picture_ids(content: Option<&Value>) -> Vec<String> {
    content
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "content" && item["content"]["type"] == "image")
        .filter_map(|item| item["content"]["attachment_id"].as_str())
        .map(str::to_string)
        .collect()
}

fn running(calls: &[Call], id: &str) -> bool {
    calls.iter().any(|c| c.id == id && !c.done)
}

/// The notice the worker writes when the person stops a turn.
pub fn stopped_notice() -> Value {
    json!({"reason": "stopped", "message": "stopped by user."})
}

/// The notice for a turn the agent ended because a person said no to what it
/// asked: nobody stopped it, and nothing went wrong.
pub fn declined_notice() -> Value {
    let message = "The agent stopped when its request was declined. Tell it what to do instead.";
    json!({"reason": "declined", "message": message})
}

/// The notice for a turn the agent ended early, by ACP's `stopReason`:
/// the turn's status and stop reason alone do not tell the causes apart.
/// `cancelled` is the agent's own stop here: the caller asks only when no
/// stop was sent to it.
pub fn early_stop_notice(acp: Option<&str>) -> Option<Value> {
    let message = match acp? {
        "refusal" => {
            "The agent refused this request. It may not remember this message in the next turn."
        }
        "max_tokens" => "The agent stopped: its reply reached the token limit.",
        "max_turn_requests" => {
            "The agent stopped: it reached its limit of model requests for one turn."
        }
        "cancelled" => "The agent stopped the turn itself.",
        _ => return None,
    };
    Some(json!({"reason": acp, "message": message, "tone": "warn"}))
}

fn text(t: &str) -> Value {
    json!({"type": "text", "text": t})
}

/// The plan as a checklist: a count, then one line per entry, bounded.
/// `total`: the plan's length when `entries` is only its start, else at most `entries.len()`.
fn plan_text(entries: &[Value], total: usize) -> String {
    if entries.is_empty() {
        return "The plan is empty.".into();
    }
    fn status(entry: &Value) -> Option<&str> {
        entry.get("status").and_then(Value::as_str)
    }
    let done = entries
        .iter()
        .filter(|e| status(e) == Some("completed"))
        .count();
    let total = total.max(entries.len());
    let mut lines = vec![format!("Plan: {done} of {total} done")];
    for entry in entries.iter().take(MAX_PLAN_ENTRIES) {
        let mark = match status(entry) {
            Some("completed") => "[x] ",
            Some("in_progress") => "[>] ",
            Some("pending") => "[ ] ",
            _ => "[?] ",
        };
        let content = entry.get("content").and_then(Value::as_str);
        let content = single_line(content.unwrap_or_default(), MAX_PLAN_ENTRY_CHARS);
        lines.push(format!("{mark}{content}"));
    }
    if total > MAX_PLAN_ENTRIES {
        lines.push(format!("… and {} more", total - MAX_PLAN_ENTRIES));
    }
    lines.join("\n")
}

fn present<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.get(key).filter(|v| !v.is_null())
}

/// The text content of a finished call and one line per diff; without
/// either, its terminal's output; without that, its raw output as JSON;
/// without that, `(no output)`, unless the call has pictures to show, which
/// say it then.
fn result_text(update: &Value, terminal: Option<String>, pictures: bool) -> Option<String> {
    let lines = update.get("content").map(content_lines).unwrap_or_default();
    let terminal = terminal.filter(|t| !t.is_empty());
    // Blank text gives way to a terminal's output, and stays the result without one.
    if !lines.is_empty() && (terminal.is_none() || any_text(&lines)) {
        return Some(lines.join("\n"));
    }
    if let Some(output) = terminal {
        return Some(output);
    }
    match present(update, "rawOutput") {
        Some(raw) => Some(raw.to_string()),
        None if pictures => None,
        None => Some("(no output)".to_string()),
    }
}

fn has_text(content: Option<&Value>) -> bool {
    content.is_some_and(|c| any_text(&content_lines(c)))
}

fn any_text(lines: &[String]) -> bool {
    lines.iter().any(|line| !line.trim().is_empty())
}

/// A tool call's `content`: its text, and one line per diff. A text that
/// only repeats the item before it, give or take the space around it, is
/// left out: an agent may send a result's text and the same text again as
/// its fallback.
pub(crate) fn content_lines(content: &Value) -> Vec<String> {
    let mut before = "";
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| match item.get("type").and_then(Value::as_str) {
            Some("content") => {
                // An item that is no text (an image) ends the run of repeats.
                let text = item.pointer("/content/text").and_then(Value::as_str);
                let said = text.map(str::trim).unwrap_or_default();
                let repeats = !said.is_empty() && said == before;
                before = said;
                text.filter(|_| !repeats).map(str::to_string)
            }
            kind => {
                before = "";
                let path = item.get("path").and_then(Value::as_str);
                path.filter(|_| kind == Some("diff"))
                    .map(|path| format!("Edited {path}"))
            }
        })
        .collect()
}

pub(crate) fn cap(mut text: String) -> String {
    if text.len() > MAX_RESULT_BYTES {
        text.truncate(text.floor_char_boundary(MAX_RESULT_BYTES));
        text.push_str(TRUNCATED);
    }
    text
}

/// Whether `slot` changed as it took `value`.
fn set(slot: &mut Value, value: Value) -> bool {
    let changed = *slot != value;
    *slot = value;
    changed
}

/// The entry of the result for the call `id` in the turn `turn_id`.
fn result_id(turn_id: &str, id: &str) -> String {
    format!("e_{turn_id}_{}", sanitize(id))
}

// Copied from harness/src/ids.rs: result entry ids must match the harness's.
pub(crate) fn sanitize(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";

    let mut encoded = String::with_capacity(s.len());
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('~');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text(t: &str) -> Value {
        json!({"type": "text", "text": t})
    }

    fn message(t: &str) -> Value {
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": t}})
    }

    fn thought(t: &str) -> Value {
        json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": t}})
    }

    fn ls_call() -> Value {
        json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "c1",
            "title": "Run ls",
            "kind": "execute",
            "status": "pending",
            "rawInput": {"command": "ls"},
        })
    }

    fn completed(id: &str, out: &str) -> Value {
        json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": id,
            "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": out}}],
        })
    }

    fn results(writes: &[Write]) -> Vec<&Write> {
        writes
            .iter()
            .filter(|w| matches!(w, Write::AppendResult { .. }))
            .collect()
    }

    #[test]
    fn stop_reasons_follow_the_design_map() {
        assert_eq!(stop_reason(Some("end_turn")), StopReason::End);
        assert_eq!(stop_reason(Some("max_tokens")), StopReason::Length);
        assert_eq!(stop_reason(Some("max_turn_requests")), StopReason::Length);
        assert_eq!(stop_reason(Some("refusal")), StopReason::Error);
        assert_eq!(stop_reason(Some("cancelled")), StopReason::Aborted);
        assert_eq!(stop_reason(Some("x")), StopReason::End);
        assert_eq!(stop_reason(None), StopReason::End);
        assert_eq!(
            serde_json::to_value(StopReason::FunctionCall).unwrap(),
            json!("function_call")
        );
    }

    #[test]
    fn an_early_stop_says_why_and_a_normal_one_says_nothing() {
        let cases = [
            (
                "refusal",
                "The agent refused this request. It may not remember this message in the next turn.",
            ),
            (
                "max_tokens",
                "The agent stopped: its reply reached the token limit.",
            ),
            (
                "max_turn_requests",
                "The agent stopped: it reached its limit of model requests for one turn.",
            ),
            ("cancelled", "The agent stopped the turn itself."),
        ];
        for (reason, message) in cases {
            assert_eq!(
                early_stop_notice(Some(reason)),
                Some(json!({"reason": reason, "message": message, "tone": "warn"}))
            );
        }
        for other in [Some("end_turn"), Some("x"), None] {
            assert_eq!(early_stop_notice(other), None);
        }
    }

    #[test]
    fn chunks_open_one_message_and_merge_text_and_thinking() {
        let mut m = Mapper::new("t1");
        assert_eq!(
            m.update(&thought("Th")),
            vec![Write::OpenAssistant {
                entry_id: "e_t1_1_assistant".into(),
                content: vec![json!({"type": "thinking", "text": "Th"})],
            }]
        );
        m.update(&message("Hel"));
        assert_eq!(
            m.update(&message("lo")),
            vec![Write::Stream {
                entry_id: "e_t1_1_assistant".into(),
                content: vec![json!({"type": "thinking", "text": "Th"}), text("Hello")],
            }]
        );
    }

    /// An agent may announce a call bare, and tell what it is and which
    /// files it touches only later: OpenCode's input comes so.
    #[test]
    fn what_a_call_is_for_may_come_after_it() {
        let mut m = Mapper::new("t1");
        m.update(&json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "edit"}));
        let known = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "in_progress",
            "title": "a.rs", "kind": "edit", "locations": [{"path": "/w/a.rs"}], "rawInput": {"filePath": "/w/a.rs"}});
        let arguments = json!({"title": "a.rs", "kind": "edit", "locations": [{"path": "/w/a.rs"}],
            "input": {"filePath": "/w/a.rs"}});
        let writes = m.update(&known);
        assert!(
            matches!(&writes[..], [Write::Stream { content, .. }]
                if content[0]["function_id"] == "agent::edit" && content[0]["arguments"] == arguments),
            "{writes:?}"
        );
        // The same again changes nothing.
        assert!(m.update(&known).is_empty());
        let done =
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed"});
        let writes = m.update(&done);
        assert!(
            matches!(writes.last(), Some(Write::AppendResult { function_id, .. }) if function_id == "agent::edit"),
            "{writes:?}"
        );
    }

    #[test]
    fn a_tool_call_is_an_agent_kind_function_call() {
        let mut m = Mapper::new("t1");
        assert_eq!(
            m.update(&ls_call()),
            vec![Write::OpenAssistant {
                entry_id: "e_t1_1_assistant".into(),
                content: vec![json!({
                    "type": "function_call",
                    "id": "c1",
                    "function_id": "agent::execute",
                    "arguments": {"title": "Run ls", "kind": "execute", "input": {"command": "ls"}},
                })],
            }]
        );
        let writes =
            m.update(&json!({"sessionUpdate": "tool_call", "toolCallId": "c2", "title": "Think"}));
        let Write::Stream { content, .. } = &writes[0] else {
            panic!("{writes:?}")
        };
        assert_eq!(content[1]["function_id"], "agent::other");
        assert_eq!(
            content[1]["arguments"],
            json!({"title": "Think", "kind": "other"})
        );
    }

    #[test]
    fn a_non_terminal_update_merges_title_and_input() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let writes = m.update(&json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "c1",
            "status": "in_progress",
            "title": "Run ls -la",
            "rawInput": {"command": "ls -la"},
        }));
        let Write::Stream { content, .. } = &writes[0] else {
            panic!("{writes:?}")
        };
        assert_eq!(
            content[0]["arguments"],
            json!({"title": "Run ls -la", "kind": "execute", "input": {"command": "ls -la"}})
        );
    }

    #[test]
    fn the_first_result_closes_the_message_then_appends_the_result() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let writes = m.update(&completed("c1", "a.txt"));
        assert_eq!(writes.len(), 2, "{writes:?}");
        assert!(matches!(
            &writes[0],
            Write::CloseAssistant { entry_id, stop_reason: StopReason::FunctionCall, .. }
                if entry_id == "e_t1_1_assistant"
        ));
        assert_eq!(
            writes[1],
            Write::AppendResult {
                entry_id: "e_t1_c1".into(),
                call_id: "c1".into(),
                function_id: "agent::execute".into(),
                content: vec![text("a.txt")],
                details: Value::Null,
                is_error: false,
            }
        );
    }

    #[test]
    fn an_update_for_an_unknown_call_is_a_call_first() {
        let mut m = Mapper::new("t1");
        let mut update = completed("c9", "done");
        update["kind"] = json!("read");
        let writes = m.update(&update);
        assert!(
            matches!(&writes[0], Write::OpenAssistant { content, .. } if content[0]["function_id"] == "agent::read")
        );
        assert!(matches!(&writes[1], Write::CloseAssistant { .. }));
        assert!(matches!(&writes[2], Write::AppendResult { call_id, .. } if call_id == "c9"));
    }

    #[test]
    fn text_after_unresolved_calls_starts_a_new_message() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let writes = m.update(&message("next"));
        assert_eq!(writes.len(), 2, "{writes:?}");
        assert!(matches!(
            &writes[0],
            Write::CloseAssistant { entry_id, stop_reason: StopReason::FunctionCall, .. }
                if entry_id == "e_t1_1_assistant"
        ));
        assert_eq!(
            writes[1],
            Write::OpenAssistant {
                entry_id: "e_t1_2_assistant".into(),
                content: vec![text("next")],
            }
        );
        // The call's late result leaves the new message open.
        assert_eq!(results(&m.update(&completed("c1", "x"))).len(), 1);
        assert!(matches!(&m.update(&message("!"))[0], Write::Stream { .. }));
    }

    #[test]
    fn a_failed_update_is_an_error_result_and_a_diff_is_one_line() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let writes = m.update(&json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "c1",
            "status": "failed",
            "content": [
                {"type": "content", "content": {"type": "text", "text": "partly"}},
                {"type": "diff", "path": "a.rs", "oldText": "a", "newText": "b"},
            ],
        }));
        let Write::AppendResult {
            content, is_error, ..
        } = &writes[1]
        else {
            panic!("{writes:?}")
        };
        assert!(is_error);
        assert_eq!(content, &vec![text("partly\nEdited a.rs")]);
    }

    // Prevents: a command's output showing twice when the agent sends it as
    // the result's text and again, trimmed, as its fallback text (omp).
    #[test]
    fn a_text_the_content_repeats_is_shown_once() {
        let item = |t: &str| json!({"type": "content", "content": {"type": "text", "text": t}});
        let lines = |items: Value| content_lines(&items);
        assert_eq!(
            lines(json!([item("$ echo hi"), item("hi\n"), item("hi")])),
            ["$ echo hi", "hi\n"]
        );
        // Blank texts and diffs are no repeats, and different texts both stay.
        let diff = json!({"type": "diff", "path": "a.rs"});
        assert_eq!(
            lines(json!([
                item(""),
                item(" "),
                diff,
                diff,
                item("a"),
                item("a b")
            ])),
            ["", " ", "Edited a.rs", "Edited a.rs", "a", "a b"]
        );
        // Nor is one said again after an item that is no text.
        let image = json!({"type": "content", "content": {"type": "image", "data": "", "mimeType": "image/png"}});
        assert_eq!(lines(json!([item("OK"), image, item("OK")])), ["OK", "OK"]);
        // A text said again after another one is no repeat of a result.
        assert_eq!(
            lines(json!([
                item("OK"),
                item("done"),
                item("OK"),
                diff,
                item("OK")
            ])),
            ["OK", "done", "OK", "Edited a.rs", "OK"]
        );
    }

    #[test]
    fn a_result_without_content_falls_back_to_raw_output() {
        let mut m = Mapper::new("t1");
        let update = |id: &str, raw: Value| json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed", "rawOutput": raw});
        let content = |writes: Vec<Write>| match writes.into_iter().last() {
            Some(Write::AppendResult { content, .. }) => content,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            content(m.update(&update("a", json!({"n": 1})))),
            vec![text(r#"{"n":1}"#)]
        );
        assert_eq!(
            content(m.update(&update("b", Value::Null))),
            vec![text("(no output)")]
        );
    }

    #[test]
    fn results_are_capped_at_256_kib() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        // A multi-byte char straddles the cap, so the cut has to step back.
        let big = format!("a{}", "é".repeat(150 * 1024));
        let writes = m.update(&completed("c1", &big));
        let Write::AppendResult { content, .. } = &writes[1] else {
            panic!("{writes:?}")
        };
        let out = content[0]["text"].as_str().unwrap();
        assert!(out.len() <= MAX_RESULT_BYTES + "\n… [truncated]".len());
        assert!(out.ends_with("… [truncated]"));
    }

    #[test]
    fn ids_are_sanitized_like_the_harness() {
        let mut m = Mapper::new("t1");
        let writes = m.update(&completed("a/b c", "x"));
        assert!(matches!(
            results(&writes)[0],
            Write::AppendResult { entry_id, .. } if entry_id == "e_t1_a~2Fb~20c"
        ));
    }

    #[test]
    fn finish_error_without_a_message_opens_one() {
        let mut m = Mapper::new("t1");
        assert_eq!(
            m.finish(End::Error("boom".into())),
            vec![
                Write::OpenAssistant {
                    entry_id: "e_t1_1_assistant".into(),
                    content: vec![text("boom")],
                },
                Write::CloseAssistant {
                    entry_id: "e_t1_1_assistant".into(),
                    content: vec![text("boom")],
                    stop_reason: StopReason::Error,
                },
            ]
        );
    }

    #[test]
    fn finish_gives_unresolved_calls_an_error_result() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        m.update(&message("waiting"));
        let writes = m.finish(End::Stop(StopReason::Aborted));
        assert_eq!(writes.len(), 2, "{writes:?}");
        assert!(matches!(
            &writes[0],
            Write::CloseAssistant { entry_id, stop_reason: StopReason::Aborted, .. }
                if entry_id == "e_t1_2_assistant"
        ));
        assert_eq!(
            writes[1],
            Write::AppendResult {
                entry_id: "e_t1_c1".into(),
                call_id: "c1".into(),
                function_id: "agent::execute".into(),
                content: vec![text("The agent did not report a result for this call.")],
                details: Value::Null,
                is_error: true,
            }
        );
    }

    #[test]
    fn finish_stop_with_nothing_open_writes_nothing() {
        let mut m = Mapper::new("t1");
        assert_eq!(m.finish(End::Stop(StopReason::End)), vec![]);
        m.update(&ls_call());
        m.update(&completed("c1", "x"));
        assert_eq!(m.finish(End::Stop(StopReason::End)), vec![]);
    }

    #[test]
    fn session_info_and_unknown_updates_are_ignored() {
        let mut m = Mapper::new("t1");
        for kind in [
            "session_info_update",
            "user_message_chunk",
            "plan_update",
            "plan_removed",
            "zzz",
        ] {
            let update = json!({"sessionUpdate": kind, "content": {"type": "text", "text": "x"}, "entries": []});
            assert_eq!(m.update(&update), vec![], "{kind}");
        }
    }

    fn plan(entries: &[(&str, &str)]) -> Value {
        let entries: Vec<Value> = entries
            .iter()
            .map(|(content, status)| json!({"content": content, "priority": "medium", "status": status}))
            .collect();
        json!({"sessionUpdate": "plan", "entries": entries})
    }

    fn plan_a() -> Value {
        plan(&[
            ("Read", "completed"),
            ("Test", "in_progress"),
            ("Ship", "pending"),
        ])
    }

    fn plan_b() -> Value {
        plan(&[
            ("Read", "completed"),
            ("Test", "completed"),
            ("Ship", "pending"),
        ])
    }

    #[test]
    fn a_plan_is_one_call_whose_result_follows_the_latest_plan() {
        let mut m = Mapper::new("t1");
        let call = json!({"type": "function_call", "id": "plan_t1", "function_id": "agent::plan", "arguments": {"title": "Plan", "kind": "plan"}});
        assert_eq!(
            m.update(&plan_a()),
            vec![
                Write::OpenAssistant {
                    entry_id: "e_t1_1_assistant".into(),
                    content: vec![call.clone()],
                },
                Write::CloseAssistant {
                    entry_id: "e_t1_1_assistant".into(),
                    content: vec![call],
                    stop_reason: StopReason::FunctionCall,
                },
                Write::AppendResult {
                    entry_id: "e_t1_plan_t1".into(),
                    call_id: "plan_t1".into(),
                    function_id: "agent::plan".into(),
                    content: vec![text("Plan: 1 of 3 done\n[x] Read\n[>] Test\n[ ] Ship")],
                    details: Value::Null,
                    is_error: false,
                },
            ]
        );
        assert_eq!(m.update(&plan_a()), vec![]);
        assert_eq!(
            m.update(&plan_b()),
            vec![Write::UpdateResult {
                entry_id: "e_t1_plan_t1".into(),
                content: vec![text("Plan: 2 of 3 done\n[x] Read\n[x] Test\n[ ] Ship")],
            }]
        );
        assert_eq!(m.finish(End::Stop(StopReason::End)), vec![]);
    }

    #[test]
    fn a_plan_after_an_agent_call_with_its_id_takes_the_next_id() {
        let mut m = Mapper::new("t1");
        m.update(&json!({"sessionUpdate": "tool_call", "toolCallId": "plan_t1", "title": "x"}));
        let writes = m.update(&plan_a());
        let Some(Write::AppendResult {
            entry_id, call_id, ..
        }) = writes.last()
        else {
            panic!("{writes:?}")
        };
        assert_eq!(call_id, "plan_t1_2");
        assert_eq!(entry_id, "e_t1_plan_t1_2");
        let writes = m.update(&completed("plan_t1", "ok"));
        assert_eq!(
            results(&writes),
            [&Write::AppendResult {
                entry_id: "e_t1_plan_t1".into(),
                call_id: "plan_t1".into(),
                function_id: "agent::other".into(),
                content: vec![text("ok")],
                details: Value::Null,
                is_error: false,
            }]
        );
    }

    #[test]
    fn plan_text_marks_statuses_and_is_bounded() {
        let long = format!("a\nb{}", "c".repeat(297));
        let entries = vec![
            json!({"content": "x", "status": "skipped"}),
            json!({"status": "pending"}),
            json!("not an object"),
            json!({"content": long, "status": "pending"}),
        ];
        let out = plan_text(&entries, 0);
        let lines: Vec<&str> = out.split('\n').collect();
        assert_eq!(lines[0], "Plan: 0 of 4 done");
        assert_eq!(lines[1], "[?] x");
        assert_eq!(lines[2], "[ ] ");
        assert_eq!(lines[3], "[?] ");
        let cut = lines[4].strip_prefix("[ ] ").unwrap();
        assert!(cut.starts_with("a bc"), "{cut}");
        assert_eq!(cut.chars().count(), 200);
        assert_eq!(lines.len(), 5);

        let many: Vec<Value> = (0..60)
            .map(|i| json!({"content": format!("s{i}"), "status": if i < 55 { "completed" } else { "pending" }}))
            .collect();
        let out = plan_text(&many, 0);
        let lines: Vec<&str> = out.split('\n').collect();
        assert_eq!(lines.len(), 1 + 50 + 1);
        assert_eq!(lines[0], "Plan: 55 of 60 done");
        assert_eq!(lines[50], "[x] s49");
        assert_eq!(lines[51], "… and 10 more");
    }

    #[test]
    fn a_plan_cut_to_the_card_says_its_whole_length() {
        let entries: Vec<Value> = (0..MAX_PLAN_ENTRIES)
            .map(|i| json!({"content": format!("s{i}"), "status": "pending"}))
            .collect();
        let mut m = Mapper::new("t1");
        let out = m.update(&json!({"sessionUpdate": "plan", "entries": entries, "total": 100_000}));
        let t = m.plan.as_ref().map(|(_, t)| t.as_str()).unwrap();
        assert!(!out.is_empty());
        assert!(t.starts_with("Plan: 0 of 100000 done\n"), "{t}");
        assert!(t.ends_with("\n… and 99950 more"), "{t}");
    }

    #[test]
    fn an_empty_first_plan_writes_nothing_and_a_later_empty_plan_says_so() {
        let mut m = Mapper::new("t1");
        let empty = json!({"sessionUpdate": "plan", "entries": []});
        assert_eq!(m.update(&empty), vec![]);
        assert_eq!(m.update(&json!({"sessionUpdate": "plan"})), vec![]);
        assert!(m.wrote_nothing());
        m.update(&plan_a());
        let emptied = vec![Write::UpdateResult {
            entry_id: "e_t1_plan_t1".into(),
            content: vec![text("The plan is empty.")],
        }];
        assert_eq!(m.update(&empty), emptied);
        m.update(&plan_a());
        assert_eq!(m.update(&json!({"sessionUpdate": "plan"})), emptied);
    }

    #[test]
    fn text_after_a_plan_opens_a_new_message() {
        let mut m = Mapper::new("t1");
        m.update(&plan_a());
        assert_eq!(
            m.update(&message("hi")),
            vec![Write::OpenAssistant {
                entry_id: "e_t1_2_assistant".into(),
                content: vec![text("hi")],
            }]
        );
    }

    #[test]
    fn a_card_is_a_harness_ask_call_and_its_result() {
        let mut m = Mapper::new("t1");
        let details = json!({"question_id": "q_t1_1", "status": "awaiting_answer"});
        let writes = m.card("q_t1_1", json!({"questions": []}), details.clone());
        assert_eq!(writes.len(), 3, "{writes:?}");
        assert!(matches!(
            &writes[0],
            Write::OpenAssistant { content, .. }
                if content[0] == json!({"type": "function_call", "id": "q_t1_1", "function_id": "harness::ask", "arguments": {"questions": []}})
        ));
        assert!(matches!(
            &writes[1],
            Write::CloseAssistant {
                stop_reason: StopReason::FunctionCall,
                ..
            }
        ));
        assert_eq!(
            writes[2],
            Write::AppendResult {
                entry_id: "e_t1_q_t1_1".into(),
                call_id: "q_t1_1".into(),
                function_id: "harness::ask".into(),
                content: vec![text("Waiting for the person's answer.")],
                details,
                is_error: false,
            }
        );
    }

    fn progress(id: &str, out: &str) -> Value {
        let mut update = completed(id, out);
        update["status"] = json!("in_progress");
        update
    }

    #[test]
    fn content_while_a_call_runs_is_its_progress_and_the_result_keeps_it() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let writes = m.update(&progress("c1", "a.txt"));
        let [Write::Stream { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        assert_eq!(content[0]["arguments"]["progress"], "a.txt");
        assert!(m.update(&progress("c1", "a.txt")).is_empty());

        // Text closes the message; the call's block is rewritten in place.
        m.update(&message("waiting"));
        let writes = m.update(&progress("c1", "a.txt\nb.txt"));
        let [
            Write::Rewrite {
                entry_id,
                content,
                stop_reason,
            },
        ] = &writes[..]
        else {
            panic!("{writes:?}")
        };
        assert_eq!(entry_id, "e_t1_1_assistant");
        assert_eq!(*stop_reason, StopReason::FunctionCall);
        assert_eq!(content[0]["arguments"]["progress"], "a.txt\nb.txt");

        // The last update carries only its status.
        let done =
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed"});
        let writes = m.update(&done);
        let [Write::AppendResult { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        assert_eq!(content, &vec![text("a.txt\nb.txt")]);
        assert!(m.update(&progress("c1", "late")).is_empty());
    }

    #[test]
    fn content_on_the_first_tool_call_is_its_progress() {
        let mut m = Mapper::new("t1");
        let mut call = ls_call();
        call["status"] = json!("in_progress");
        call["content"] = completed("c1", "a.txt")["content"].clone();
        let writes = m.update(&call);
        let Some(Write::Stream { content, .. }) = writes.last() else {
            panic!("{writes:?}")
        };
        assert_eq!(content[0]["arguments"]["progress"], "a.txt");
    }

    /// Two calls of one message: it is held while the second runs.
    #[test]
    fn a_kind_that_comes_after_the_result_changes_nothing() {
        let mut m = Mapper::new("t1");
        for id in ["c1", "c2"] {
            m.update(
                &json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": "x",
                             "kind": "other", "status": "in_progress"}),
            );
        }
        let writes = m.update(&completed("c1", "a.txt"));
        let result = writes.iter().find_map(|w| match w {
            Write::AppendResult { function_id, .. } => Some(function_id.as_str()),
            _ => None,
        });
        assert_eq!(result, Some("agent::other"));
        let late = |id: &str| json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "kind": "read"});
        assert!(m.update(&late("c1")).is_empty());
        // The one that still runs takes it.
        let writes = m.update(&late("c2"));
        let [Write::Rewrite { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        let kinds = content
            .iter()
            .map(|b| (&b["function_id"], &b["arguments"]["kind"]));
        assert_eq!(
            kinds.collect::<Vec<_>>(),
            [
                (&json!("agent::other"), &json!("other")),
                (&json!("agent::read"), &json!("read"))
            ]
        );
    }

    #[test]
    fn a_settled_call_keeps_no_output() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        m.update(&completed("c1", "a.txt"));
        m.update(&completed("c1", "late"));
        assert!(m.calls[0].content.is_none() && m.calls[0].raw_output.is_none());
    }

    #[test]
    fn an_attached_call_outlives_finish_and_settles_once() {
        let mut m = Mapper::new("t1");
        m.attach("sub_1", "agent::subagent", json!({"title": "Explore"}));
        let writes = m.finish(End::Stop(StopReason::End));
        let [Write::CloseAssistant { stop_reason, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        assert_eq!(*stop_reason, StopReason::End);
        let writes = m.settle("sub_1", vec![text("done")], false).unwrap();
        assert!(matches!(
            &writes[..],
            [Write::AppendResult { entry_id, function_id, .. }]
                if entry_id == "e_t1_sub_1" && function_id == "agent::subagent"
        ));
        assert!(m.settle("sub_1", vec![text("again")], false).is_none());
        assert!(m.settle("other", vec![text("x")], false).is_none());
    }

    #[test]
    fn a_notice_has_a_turn_scoped_id() {
        let mut m = Mapper::new("t1");
        assert_eq!(
            m.notice("stopped", stopped_notice()),
            vec![Write::Notice {
                entry_id: "e_t1_stopped".into(),
                data: json!({"reason": "stopped", "message": "stopped by user."}),
            }]
        );
    }

    fn picture(id: &str, data: &str) -> Value {
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mime": "image/png", "data": data, "attachment_id": id}})
    }

    fn image(id: &str, data: &str) -> Value {
        json!({"type": "image", "mime": "image/png", "data": data, "attachment_id": id})
    }

    #[test]
    fn a_picture_sits_between_the_text_streams_without_its_bytes_and_closes_with_them() {
        let mut m = Mapper::new("t1");
        m.update(&message("Before"));
        assert_eq!(
            m.update_prepared(&picture("a_1", "QUJD")),
            vec![Write::Stream {
                entry_id: "e_t1_1_assistant".into(),
                content: vec![text("Before"), image("a_1", "")],
            }]
        );
        let writes = m.update(&message("after"));
        let [Write::Stream { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        assert_eq!(
            content,
            &vec![text("Before"), image("a_1", ""), text("after")]
        );
        // The text after the picture is a new text block, and the reply's.
        assert_eq!(m.last_text(), "after");
        assert_eq!(
            m.finish(End::Stop(StopReason::End)),
            vec![Write::CloseAssistant {
                entry_id: "e_t1_1_assistant".into(),
                content: vec![text("Before"), image("a_1", "QUJD"), text("after")],
                stop_reason: StopReason::End,
            }]
        );
        assert!(m.images.is_empty(), "nothing writes them again");
    }

    #[test]
    fn the_close_carries_pictures_inline_only_within_the_budget() {
        let big = "A".repeat(INLINE_BUDGET / 2 + 1);
        let mut m = Mapper::new("t1");
        m.update_prepared(&picture("a_1", &big));
        m.update_prepared(&picture("a_2", &big));
        m.update_prepared(&picture("a_3", "QUJD"));
        let writes = m.finish(End::Stop(StopReason::End));
        let [Write::CloseAssistant { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        // The second big one would pass the budget: a reader fetches it by id.
        assert_eq!(content[0]["data"].as_str().map(str::len), Some(big.len()));
        assert_eq!(content[1], image("a_2", ""));
        assert_eq!(content[2], image("a_3", "QUJD"));
        assert!(m.images.is_empty());
    }

    #[test]
    fn the_messages_text_counts_against_the_budget_too() {
        let half = "x".repeat(INLINE_BUDGET / 2);
        let big = "A".repeat(INLINE_BUDGET / 2 + 1);
        let mut m = Mapper::new("t1");
        m.update(&message(&half));
        // Alone it would fit; after the text it would carry the write past
        // the frame, so it streams as its line.
        let unparked = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mime": "image/png", "data": big}});
        let writes = m.update_prepared(&unparked);
        let [Write::Stream { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        assert_eq!(content.len(), 1);
        let line = content[0]["text"].as_str().unwrap();
        assert!(line.ends_with("x[image: image/png, not shown]"));
        // A parked one keeps its block, and is read by its id.
        m.update_prepared(&picture("a_1", &big));
        m.update_prepared(&picture("a_2", "QUJD"));
        let writes = m.finish(End::Stop(StopReason::End));
        let [Write::CloseAssistant { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        assert_eq!(content[1], image("a_1", ""));
        assert_eq!(content[2], image("a_2", "QUJD"));
        assert!(written_len(content) <= INLINE_BUDGET);
    }

    #[test]
    fn a_tool_results_text_counts_against_the_budget_too() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let fill = "A".repeat(INLINE_BUDGET - 1024);
        let update = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "c1",
            "status": "completed",
            "content": [
                {"type": "content", "content": {"type": "text", "text": "x".repeat(4096)}},
                {"type": "content", "content": image("a_1", &fill)},
            ],
        });
        let writes = m.update_prepared(&update);
        let Write::AppendResult { content, .. } = &writes[1] else {
            panic!("{writes:?}")
        };
        assert_eq!(content[1], image("a_1", ""));
    }

    #[test]
    fn a_replaced_or_unfinished_calls_pictures_let_their_bytes_go() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let snapshot = |id: &str| {
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "c1",
                "status": "in_progress",
                "content": [{"type": "content", "content": image(id, "QUJD")}],
            })
        };
        m.update_prepared(&snapshot("a_1"));
        assert!(m.images.contains_key("a_1"));
        m.update_prepared(&snapshot("a_2"));
        assert_eq!(m.images.keys().collect::<Vec<_>>(), ["a_2"]);
        // The turn ends with the call still running: no result holds it.
        let writes = m.finish(End::Stop(StopReason::Aborted));
        assert!(!results(&writes).is_empty());
        assert!(m.images.is_empty());
    }

    #[test]
    fn a_picture_that_could_not_be_parked_counts_against_the_budget_at_once() {
        let big = "A".repeat(INLINE_BUDGET / 2 + 1);
        let unparked = |data: &str| json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mime": "image/png", "data": data}});
        let mut m = Mapper::new("t1");
        m.update_prepared(&unparked(&big));
        // The second would carry the streamed message past the frame.
        let writes = m.update_prepared(&unparked(&big));
        let [Write::Stream { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        assert_eq!(content[1], text("[image: image/png, not shown]"));
        m.update_prepared(&picture("a_1", "QUJD"));
        let writes = m.finish(End::Stop(StopReason::End));
        let [Write::CloseAssistant { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        assert_eq!(content.len(), 3);
        assert_eq!(content[0]["data"].as_str().map(str::len), Some(big.len()));
        assert_eq!(content[1], text("[image: image/png, not shown]"));
        assert_eq!(content[2], image("a_1", "QUJD"));
    }

    #[test]
    fn a_tool_results_unparked_pictures_stay_within_the_budget() {
        let big = "A".repeat(INLINE_BUDGET / 2 + 1);
        let unparked = json!({"type": "image", "mime": "image/png", "data": big});
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let update = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "c1",
            "status": "completed",
            "content": [
                {"type": "content", "content": unparked},
                {"type": "content", "content": unparked},
                {"type": "content", "content": image("a_1", "QUJD")},
            ],
        });
        let writes = m.update_prepared(&update);
        let Write::AppendResult { content, .. } = &writes[1] else {
            panic!("{writes:?}")
        };
        assert_eq!(content.len(), 3);
        assert_eq!(content[0]["data"].as_str().map(str::len), Some(big.len()));
        assert_eq!(content[1], text("[image: image/png, not shown]"));
        // The parked one still fits beside the first.
        assert_eq!(content[2], image("a_1", "QUJD"));
    }

    #[test]
    fn a_tool_picture_past_the_budget_still_leaves_the_raw_output() {
        let big = "A".repeat(INLINE_BUDGET + 1);
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let update = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "c1",
            "status": "completed",
            "content": [{"type": "content", "content": image("a_1", &big)}],
            "rawOutput": {"shot": big},
        });
        let writes = m.update_prepared(&update);
        let Write::AppendResult { content, .. } = &writes[1] else {
            panic!("{writes:?}")
        };
        assert_eq!(
            content,
            &vec![text(r#"{"shot":"<image>"}"#), image("a_1", "")]
        );
    }

    #[test]
    fn a_picture_not_prepared_is_the_not_shown_line_however_it_is_spelled() {
        let mut m = Mapper::new("t1");
        let raw = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mimeType": "image/png", "data": "QUJD"}});
        assert_eq!(
            m.update(&raw),
            vec![Write::OpenAssistant {
                entry_id: "e_t1_1_assistant".into(),
                content: vec![text("[image: image/png, not shown]")],
            }]
        );
        // An agent's own `mime` key doesn't pass for a resolved picture.
        let forged = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mime": "image/svg+xml", "data": "PHN2Zy8+"}});
        m.update(&forged);
        let blob = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "resource", "resource": {"uri": "file:///w/a.png", "mimeType": "image/png", "blob": "QUJD"}}});
        m.update(&blob);
        let link = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "resource_link", "uri": "file:///w/b.png", "name": "b.png"}});
        let writes = m.update(&link);
        let [Write::Stream { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        assert_eq!(
            content,
            &vec![text(
                "[image: image/png, not shown][image: image, not shown][image: a.png, not shown][b.png](file:///w/b.png)"
            )]
        );
        assert!(m.images.is_empty());
        m.close_open();
        m.update(&ls_call());
        let update = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "c1",
            "status": "completed",
            "content": [
                {"type": "content", "content": {"type": "text", "text": "shot taken"}},
                {"type": "content", "content": {"type": "image", "mime": "image/svg+xml", "data": "PHN2Zy8+"}},
            ],
        });
        let writes = m.update(&update);
        let Write::AppendResult { content, .. } = &writes[1] else {
            panic!("{writes:?}")
        };
        assert_eq!(
            content,
            &vec![text("shot taken\n[image: image, not shown]")]
        );
        assert!(m.images.is_empty());
    }

    #[test]
    fn a_settled_call_is_known_so_its_late_updates_are_not_prepared() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        assert!(!m.settled(&progress("c1", "a.txt")));
        m.update(&completed("c1", "done"));
        assert!(m.settled(&progress("c1", "a.txt")));
        assert!(!m.settled(&message("c1")));
    }

    #[test]
    fn a_picture_without_an_id_keeps_its_bytes_while_it_streams() {
        let mut m = Mapper::new("t1");
        let inline = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "image", "mime": "image/png", "data": "QUJD"}});
        assert_eq!(
            m.update_prepared(&inline),
            vec![Write::OpenAssistant {
                entry_id: "e_t1_1_assistant".into(),
                content: vec![json!({"type": "image", "mime": "image/png", "data": "QUJD"})],
            }]
        );
    }

    #[test]
    fn a_picture_after_a_running_call_opens_a_new_message_and_a_rewrite_keeps_its_bytes() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        // The call's message closes and is held; the picture opens the next.
        m.update_prepared(&picture("a_1", "QUJD"));
        let writes = m.update(&progress("c1", "a.txt"));
        let [Write::Rewrite { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        assert_eq!(content[0]["id"], "c1");
        let writes = m.finish(End::Stop(StopReason::End));
        let Write::CloseAssistant {
            entry_id, content, ..
        } = &writes[0]
        else {
            panic!("{writes:?}")
        };
        assert_eq!(entry_id, "e_t1_2_assistant");
        assert_eq!(content, &vec![image("a_1", "QUJD")]);
    }

    #[test]
    fn a_held_message_rewritten_keeps_its_pictures_bytes() {
        let mut m = Mapper::new("t1");
        m.update_prepared(&picture("a_1", "QUJD"));
        m.update(&ls_call());
        m.update(&message("waiting"));
        let writes = m.update(&progress("c1", "a.txt"));
        let [Write::Rewrite { content, .. }] = &writes[..] else {
            panic!("{writes:?}")
        };
        assert_eq!(content[0], image("a_1", "QUJD"));
        m.update(&completed("c1", "done"));
        assert!(m.images.is_empty(), "released with the held message");
    }

    #[test]
    fn a_tool_picture_is_a_result_image_and_its_raw_output_loses_the_base64() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let update = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "c1",
            "status": "completed",
            "content": [{"type": "content", "content": image("a_1", "QUJD")}],
            "rawOutput": {"image": {"data": "QUJD"}, "note": "kept"},
        });
        let writes = m.update_prepared(&update);
        let Write::AppendResult { content, .. } = &writes[1] else {
            panic!("{writes:?}")
        };
        assert_eq!(
            content,
            &vec![
                text(r#"{"image":{"data":"<image>"},"note":"kept"}"#),
                image("a_1", "QUJD"),
            ]
        );
        assert!(m.images.is_empty());
    }

    #[test]
    fn a_tool_pictures_text_comes_first_and_the_raw_output_is_not_used() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let update = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "c1",
            "status": "completed",
            "content": [
                {"type": "content", "content": image("a_1", "QUJD")},
                {"type": "content", "content": {"type": "text", "text": "a screenshot"}},
            ],
            "rawOutput": "QUJD",
        });
        let writes = m.update_prepared(&update);
        let Write::AppendResult { content, .. } = &writes[1] else {
            panic!("{writes:?}")
        };
        assert_eq!(content, &vec![text("a screenshot"), image("a_1", "QUJD")]);
    }

    /// Prevents: one warning twice in a row, as Codex gives it for each
    /// session a review opens; and one that is left out though it is news.
    #[test]
    fn a_notice_that_only_repeats_the_line_before_is_left_out() {
        let mut m = Mapper::new("t1");
        let notice = |severity: &str| json!({"sessionUpdate": "notice", "severity": severity, "title": "Blocked"});
        let mut lines = |update: Value| m.update(&update).len();
        assert_eq!(lines(notice("warning")), 1);
        // One that writes nothing doesn't stand between them.
        assert_eq!(lines(json!({"sessionUpdate": "made_up"})), 0);
        assert_eq!(lines(notice("warning")), 0);
        assert_eq!(lines(notice("info")), 1);
        assert_eq!(lines(notice("warning")), 1);
        let words = json!({"type": "text", "text": "Go on."});
        assert_eq!(
            lines(json!({"sessionUpdate": "agent_message_chunk", "content": words})),
            1
        );
        assert_eq!(lines(notice("warning")), 1);
        // The agent said something each time.
        assert_eq!(m.said(), 5);
        m.forget_notice();
        assert_eq!(m.update(&notice("warning")).len(), 1);
    }

    #[test]
    fn an_agent_notice_is_one_line_with_its_tone() {
        let mut m = Mapper::new("t1");
        let notice = |severity: &str, title: &str, description: Option<&str>| {
            let mut n = json!({"sessionUpdate": "notice", "severity": severity, "title": title});
            if let Some(d) = description {
                n["description"] = json!(d);
            }
            n
        };
        let cases = [
            (
                notice("warning", "Codex warning", None),
                "Codex warning",
                "warn",
            ),
            (
                notice(
                    "info",
                    "Model rerouted",
                    Some("Switched from a to b (load)."),
                ),
                "Model rerouted: Switched from a to b (load).",
                "info",
            ),
            (notice("error", "Broken", None), "Broken", "error"),
            (notice("x_custom", "Odd", None), "Odd", "warn"),
            (notice("warning", "two\nlines", None), "two lines", "warn"),
        ];
        for (i, (update, message, tone)) in cases.iter().enumerate() {
            assert_eq!(
                m.update(update),
                vec![Write::Notice {
                    entry_id: format!("e_t1_agent_notice_{}", i + 1),
                    data: json!({"reason": "agent_notice", "message": message, "tone": tone}),
                }]
            );
        }
        let long = m.update(&notice("warning", &"x".repeat(1000), None));
        let [Write::Notice { data, .. }] = long.as_slice() else {
            panic!("{long:?}")
        };
        assert_eq!(data["message"].as_str().unwrap().chars().count(), 300);
        assert!(
            m.update(&json!({"sessionUpdate": "notice", "severity": "warning"}))
                .is_empty()
        );
        // Another one that only looks the same where it is cut.
        let other = notice("warning", &format!("{}y", "x".repeat(1000)), None);
        assert_eq!(m.update(&other).len(), 1);
        assert!(m.wrote_nothing());
    }

    fn compaction(id: &str, status: &str, error: Option<&str>) -> Value {
        let mut update =
            json!({"sessionUpdate": "compaction_update", "compactionId": id, "status": status});
        if let Some(error) = error {
            update["error"] = json!(error);
        }
        update
    }

    #[test]
    fn a_compaction_the_person_asked_for_has_one_notice() {
        const DONE: &str = "The agent compacted the conversation.";
        let mut m = Mapper::new("t1");
        let done = compaction_notice("asked", DONE, "info");
        // Asked for twice in one conversation, each has its own.
        for _ in 0..2 {
            let told = m.compactions_told();
            assert_eq!(m.compacted(told, Ok(())), done);
        }
        let failed = "The agent could not compact the conversation";
        assert_eq!(
            m.compacted(0, Err("Nothing to compact.".into())),
            compaction_notice("asked", &format!("{failed}: Nothing to compact."), "warn")
        );
        assert_eq!(
            m.compacted(0, Err(String::new())),
            compaction_notice("asked", &format!("{failed}."), "warn")
        );
        // The agent told it itself, before the answer.
        let told = m.compactions_told();
        m.update(&compaction("a", "completed", None));
        assert!(m.compacted(told, Ok(())).is_empty());
        // Or it began to, and tells the end after the answer.
        let told = m.compactions_told();
        m.update(&compaction("b", "in_progress", None));
        assert_eq!(m.compacted(told, Ok(())), done);
        assert!(m.update(&compaction("b", "completed", None)).is_empty());
    }

    fn compaction_notice(id: &str, message: &str, tone: &str) -> Vec<Write> {
        vec![Write::Notice {
            entry_id: format!("e_t1_compaction_{id}"),
            data: json!({"reason": "compaction", "message": message, "tone": tone}),
        }]
    }

    #[test]
    fn a_compaction_is_one_notice_when_it_ends() {
        let mut m = Mapper::new("t1");
        assert!(m.update(&compaction("a", "in_progress", None)).is_empty());
        let summary = json!({"sessionUpdate": "compaction_summary_chunk", "compactionId": "a",
            "content": {"type": "text", "text": "Summary"}});
        assert!(m.update(&summary).is_empty());
        assert!(m.wrote_nothing());
        assert_eq!(
            m.update(&compaction("a", "completed", None)),
            compaction_notice("a", "The agent compacted the conversation.", "info")
        );
        assert_eq!(m.said(), 1, "the turn is not empty");
        // The same end again, or another status after it, writes nothing.
        assert!(m.update(&compaction("a", "completed", None)).is_empty());
        assert!(
            m.update(&compaction("a", "failed", Some("late")))
                .is_empty()
        );

        // The error may come before the end, or with it; the line is one line and capped.
        m.update(&compaction("b", "in_progress", Some("too\nlarge.")));
        assert_eq!(
            m.update(&compaction("b", "failed", None)),
            compaction_notice(
                "b",
                "The agent could not compact the conversation: too large.",
                "warn"
            )
        );
        assert_eq!(
            m.update(&compaction("c", "failed", None)),
            compaction_notice("c", "The agent could not compact the conversation.", "warn")
        );
        // `error: null` clears what an earlier update gave.
        m.update(&compaction("f", "in_progress", Some("stale")));
        let mut cleared = compaction("f", "in_progress", None);
        cleared["error"] = Value::Null;
        m.update(&cleared);
        assert_eq!(
            m.update(&compaction("f", "failed", None)),
            compaction_notice("f", "The agent could not compact the conversation.", "warn")
        );
        let long = m.update(&compaction("d", "failed", Some(&"x".repeat(1000))));
        let [Write::Notice { data, .. }] = long.as_slice() else {
            panic!("{long:?}")
        };
        assert_eq!(data["message"].as_str().unwrap().chars().count(), 300);

        // Any other end, or no id, writes nothing.
        for status in ["cancelled", "paused", ""] {
            assert!(m.update(&compaction("e", status, Some("x"))).is_empty());
        }
        let no_id = json!({"sessionUpdate": "compaction_update", "status": "completed"});
        assert!(m.update(&no_id).is_empty());
    }

    /// pi-acp's first frame of a shell command: a terminal item and
    /// `_meta.terminal_info`, no text.
    fn bash_call(status: &str) -> Value {
        json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "b1",
            "title": "ls",
            "kind": "execute",
            "status": status,
            "content": [{"type": "terminal", "terminalId": "b1"}],
            "_meta": {"terminal_info": {"terminal_id": "b1", "cwd": "/work"}},
        })
    }

    /// pi-acp's later frames: the output only in `_meta.terminal_output`, the
    /// end in `_meta.terminal_exit`.
    fn bash_output(status: &str, data: Option<&str>, exit: Option<i64>) -> Value {
        let mut meta = json!({});
        if let Some(data) = data {
            meta["terminal_output"] = json!({"terminal_id": "b1", "data": data});
        }
        if let Some(code) = exit {
            meta["terminal_exit"] = json!({"terminal_id": "b1", "exit_code": code, "signal": null});
        }
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "b1", "status": status, "_meta": meta})
    }

    /// The content and error flag of the last result in `writes`.
    fn last_result(writes: &[Write]) -> (Vec<Value>, bool) {
        match writes.last() {
            Some(Write::AppendResult {
                content, is_error, ..
            }) => (content.clone(), *is_error),
            other => panic!("{other:?}"),
        }
    }

    fn progress_of(writes: &[Write]) -> Value {
        let [Write::Stream { content, .. }] = writes else {
            panic!("{writes:?}")
        };
        content[0]["arguments"]["progress"].clone()
    }

    #[test]
    fn a_commands_meta_output_is_its_progress_then_its_result_when_the_last_frame_has_only_the_exit()
     {
        let mut m = Mapper::new("t1");
        m.update(&bash_call("pending"));
        // pi's first, empty, partial result.
        assert!(m.update(&bash_output("in_progress", None, None)).is_empty());
        let writes = m.update(&bash_output("in_progress", Some("a.txt\n"), None));
        assert_eq!(progress_of(&writes), "a.txt\n");
        let writes = m.update(&bash_output("in_progress", Some("b.txt\n"), None));
        assert_eq!(progress_of(&writes), "a.txt\nb.txt\n");
        let writes = m.update(&bash_output("completed", None, Some(0)));
        assert_eq!(writes.len(), 2, "{writes:?}");
        assert!(matches!(&writes[0], Write::CloseAssistant { .. }));
        assert_eq!(last_result(&writes), (vec![text("a.txt\nb.txt\n")], false));
    }

    #[test]
    fn a_short_command_settles_with_the_output_its_last_frame_carries() {
        let mut m = Mapper::new("t1");
        m.update(&bash_call("in_progress"));
        let writes = m.update(&bash_output("completed", Some("ok\n"), Some(0)));
        assert_eq!(last_result(&writes), (vec![text("ok\n")], false));
    }

    #[test]
    fn a_failed_command_keeps_the_agents_own_exit_line_and_gets_none_added() {
        let mut m = Mapper::new("t1");
        m.update(&bash_call("in_progress"));
        let out = "boom\n\nCommand exited with code 2";
        let writes = m.update(&bash_output("failed", Some(out), Some(1)));
        assert_eq!(last_result(&writes), (vec![text(out)], true));
    }

    #[test]
    fn a_command_that_printed_nothing_keeps_no_output() {
        let mut m = Mapper::new("t1");
        m.update(&bash_call("in_progress"));
        let writes = m.update(&bash_output("completed", None, Some(0)));
        assert_eq!(last_result(&writes), (vec![text("(no output)")], false));
    }

    #[test]
    fn text_content_wins_over_meta_terminal_output() {
        let mut m = Mapper::new("t1");
        m.update(&bash_call("in_progress"));
        let mut both = bash_output("in_progress", Some("raw\n"), None);
        both["content"] = completed("b1", "text")["content"].clone();
        assert_eq!(progress_of(&m.update(&both)), "text");
        // Output alone leaves the text in the card.
        assert!(
            m.update(&bash_output("in_progress", Some("more\n"), None))
                .is_empty()
        );
        let writes = m.update(&bash_output("completed", None, Some(0)));
        assert_eq!(last_result(&writes), (vec![text("text")], false));
    }

    #[test]
    fn meta_output_drops_escape_sequences_and_keeps_its_last_64_kib_on_a_character_boundary() {
        let mut m = Mapper::new("t1");
        m.update(&bash_call("in_progress"));
        let out = "\x1b[32mok\x1b[0m\r\n50%\r100%\n";
        let writes = m.update(&bash_output("completed", Some(out), Some(0)));
        assert_eq!(last_result(&writes), (vec![text("ok\n100%\n")], false));

        let mut m = Mapper::new("t1");
        m.update(&bash_call("in_progress"));
        let half = "é".repeat(MAX_TERMINAL_BYTES / 3);
        m.update(&bash_output("in_progress", Some(&half), None));
        // An odd total puts the 64 KiB cut inside a character.
        let writes = m.update(&bash_output(
            "completed",
            Some(&format!("{half}!")),
            Some(0),
        ));
        let (content, _) = last_result(&writes);
        let out = content[0]["text"].as_str().unwrap();
        assert!(out.len() <= MAX_TERMINAL_BYTES && out.len() > MAX_TERMINAL_BYTES - 2);
        assert!(out.starts_with('é') && out.ends_with("é!"), "{}", &out[..8]);
        assert!(!out.contains('\u{FFFD}'));
    }

    #[test]
    fn identical_repeated_output_is_appended_whole() {
        let mut m = Mapper::new("t1");
        m.update(&bash_call("in_progress"));
        let lines = "ok\n".repeat(200);
        m.update(&bash_output("in_progress", Some(&lines), None));
        m.update(&bash_output("in_progress", Some(&lines), None));
        let writes = m.update(&bash_output("completed", None, Some(0)));
        assert_eq!(last_result(&writes), (vec![text(&lines.repeat(2))], false));
    }

    #[test]
    fn a_stopped_command_keeps_its_partial_output() {
        let mut m = Mapper::new("t1");
        m.update(&bash_call("in_progress"));
        m.update(&bash_output("in_progress", Some("partial\n"), None));
        let stopped =
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "b1", "status": "failed"});
        let writes = m.update(&stopped);
        assert_eq!(last_result(&writes), (vec![text("partial\n")], true));
    }

    #[test]
    fn finish_puts_a_running_commands_output_before_the_no_result_line() {
        let mut m = Mapper::new("t1");
        m.update(&bash_call("in_progress"));
        m.update(&bash_output("in_progress", Some("partial\n"), None));
        let writes = m.finish(End::Stop(StopReason::Aborted));
        let line = format!("partial\n\n{NO_RESULT}");
        assert_eq!(last_result(&writes), (vec![text(&line)], true));
    }

    #[test]
    fn a_replayed_commands_output_after_its_final_status_becomes_its_result() {
        let mut m = Mapper::new("t1");
        let writes = m.update(&bash_call("completed"));
        assert_eq!(last_result(&writes), (vec![text("(no output)")], false));
        assert_eq!(
            m.update(&bash_output("completed", Some("a.txt\n"), Some(0))),
            vec![Write::UpdateResult {
                entry_id: "e_t1_b1".into(),
                content: vec![text("a.txt\n")],
            }]
        );
        // Its terminal exited: nothing changes it any more.
        assert!(
            m.update(&bash_output("completed", Some("x"), None))
                .is_empty()
        );
    }

    #[test]
    fn frames_without_terminal_meta_map_as_before() {
        let mut m = Mapper::new("t1");
        let other_meta = json!({"claudeCode": {"toolName": "Bash"}});
        let mut call = ls_call();
        call["_meta"] = other_meta.clone();
        m.update(&call);
        let mut nothing = progress("c1", "x");
        nothing["content"] = Value::Null;
        nothing["_meta"] = other_meta.clone();
        assert_eq!(m.update(&nothing), vec![]);
        let mut done = completed("c1", "a.txt");
        done["_meta"] = other_meta.clone();
        let writes = m.update(&done);
        assert_eq!(writes.len(), 2, "{writes:?}");
        assert_eq!(last_result(&writes), (vec![text("a.txt")], false));
        for late in [
            completed("c1", "late"),
            progress("c1", "late"),
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
                   "content": null, "rawOutput": {"n": 1}, "_meta": other_meta}),
        ] {
            assert_eq!(m.update(&late), vec![], "{late}");
        }
        // No content and no raw output: `(no output)`, and nothing after it.
        let empty = json!({"sessionUpdate": "tool_call", "toolCallId": "c2", "title": "x",
                           "status": "completed", "content": null});
        let writes = m.update(&empty);
        assert_eq!(last_result(&writes), (vec![text("(no output)")], false));
        let bare = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c2", "_meta": {}});
        assert_eq!(m.update(&bare), vec![]);
    }

    #[test]
    fn a_finished_calls_fallback_result_follows_the_text_a_later_update_brings() {
        // pi-acp's replay of a read: completed with only `rawOutput`, then the text.
        let raw = json!({"role": "toolResult", "toolName": "read",
                         "content": [{"type": "text", "text": "granite"}], "isError": false});
        let mut m = Mapper::new("t1");
        let first = json!({"sessionUpdate": "tool_call", "toolCallId": "r1", "title": "read",
                           "kind": "read", "status": "completed", "rawOutput": raw});
        let (content, _) = last_result(&m.update(&first));
        assert_eq!(content, vec![text(&raw.to_string())]);
        let mut then = completed("r1", "granite");
        then["rawOutput"] = raw;
        let updated = vec![Write::UpdateResult {
            entry_id: "e_t1_r1".into(),
            content: vec![text("granite")],
        }];
        assert_eq!(m.update(&then), updated);
        // Now the result is its own text.
        assert!(m.update(&completed("r1", "again")).is_empty());

        // `(no output)` gives way the same.
        let bare = json!({"sessionUpdate": "tool_call", "toolCallId": "r2", "status": "completed"});
        let (content, _) = last_result(&m.update(&bare));
        assert_eq!(content, vec![text("(no output)")]);
        let writes = m.update(&completed("r2", "late"));
        assert!(
            matches!(&writes[..], [Write::UpdateResult { entry_id, content }]
                if entry_id == "e_t1_r2" && *content == vec![text("late")]),
            "{writes:?}"
        );
    }

    #[test]
    fn a_finished_calls_picture_result_stays_when_a_later_update_brings_text() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1",
                          "status": "completed",
                          "content": [{"type": "content", "content": image("a_1", "QUJD")}]});
        let writes = m.update_prepared(&done);
        let Write::AppendResult { content, .. } = &writes[1] else {
            panic!("{writes:?}")
        };
        assert_eq!(content, &vec![image("a_1", "QUJD")]);
        assert!(m.update(&completed("c1", "late")).is_empty());
    }

    #[test]
    fn a_finished_calls_own_text_result_stays() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        m.update(&completed("c1", "a.txt"));
        let status =
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed"});
        assert!(m.update(&status).is_empty());
        assert!(m.update(&completed("c1", "other")).is_empty());
    }

    #[test]
    fn a_blank_late_text_leaves_a_fallback_result_for_the_text_after_it() {
        let mut m = Mapper::new("t1");
        let bare = json!({"sessionUpdate": "tool_call", "toolCallId": "r1", "status": "completed"});
        let (content, _) = last_result(&m.update(&bare));
        assert_eq!(content, vec![text("(no output)")]);
        assert!(m.update(&completed("r1", "")).is_empty());
        let writes = m.update(&completed("r1", "late"));
        assert!(
            matches!(&writes[..], [Write::UpdateResult { content, .. }] if *content == vec![text("late")]),
            "{writes:?}"
        );
    }

    #[test]
    fn a_blank_text_item_does_not_hide_a_commands_output() {
        let mut m = Mapper::new("t1");
        m.update(&bash_call("in_progress"));
        let mut both = bash_output("in_progress", Some("a.txt\n"), None);
        both["content"] = completed("b1", "")["content"].clone();
        assert_eq!(progress_of(&m.update(&both)), "a.txt\n");
        let writes = m.update(&bash_output("completed", None, Some(0)));
        assert_eq!(last_result(&writes), (vec![text("a.txt\n")], false));
    }

    #[test]
    fn a_blank_text_update_without_new_output_keeps_a_commands_progress() {
        let mut m = Mapper::new("t1");
        m.update(&bash_call("in_progress"));
        m.update(&bash_output("in_progress", Some("a.txt\n"), None));
        let mut blank = bash_output("in_progress", None, None);
        blank["content"] = completed("b1", "")["content"].clone();
        assert_eq!(m.update(&blank), vec![], "the progress stays the output");
    }

    #[test]
    fn a_blank_text_result_without_a_terminal_stays_blank() {
        let mut m = Mapper::new("t1");
        m.update(&ls_call());
        assert_eq!(progress_of(&m.update(&progress("c1", ""))), "");
        let (content, _) = last_result(&m.update(&completed("c1", "")));
        assert_eq!(content, vec![text("")]);
    }
}
