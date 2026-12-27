//! The agent's own sub-agents, by ACP's sub-agents capability. The agent
//! announces each child session with a `subagent_update` on its parent's
//! session. The worker makes it an iii session nested under the
//! conversation, read-only, keeps its status, and writes the child's own
//! traffic there with the conversation's mapper and writer code. The
//! parent's transcript gets one `agent::subagent` call per child, whose
//! result is the child's reply: the agent hides its own Agent tool call.
//! An agent without the capability shows a sub-agent only as a tool call,
//! which [`crate::launch`] turns into the same updates.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::host::Host;
use crate::launch::{Launches, Read, TurnEnd};
use crate::permission::single_line;
use crate::transcript::{End, Mapper, StopReason, Write, sanitize, stop_reason};
use crate::writer::{TranscriptWriter, WRITE_TIMEOUT_MS};

pub const SUBAGENT: &str = "agent::subagent";
/// A session title is one line of this many characters at most.
const TITLE_CHARS: usize = 60;
/// The sidebar's sub-agent name.
pub(crate) const NAME_CHARS: usize = 48;
const REASON_CHARS: usize = 200;
/// A status nobody writes again leaves a child `working` for good.
const STATUS_ATTEMPTS: u32 = 3;
const STATUS_BACKOFF: Duration = Duration::from_millis(500);
/// The messages kept while their upserts and chunks come; the oldest goes first.
const MESSAGES: usize = 256;
pub const LOST: &str =
    "The agent's process ended while this sub-agent worked, so how it ended is not known.";
const UNKNOWN: &str = "The agent no longer reports this sub-agent, so how it ended is not known.";

/// The iii session of the ACP child `child` of the conversation
/// `conversation`: session-manager's own `s_` and 32 hex digits, the same
/// wherever and however often it is computed, so a restart or a replay finds
/// the same session.
pub fn child_session_id(conversation: &str, child: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(format!("{conversation}\n{child}")));
    format!("s_{}", &digest[..32])
}

/// How a child's work ended.
enum Outcome {
    Finished,
    Stopped,
    Failed(String),
    /// Idle with no stop reason, or one the worker does not name.
    Ended(Option<String>),
    Unknown,
    Lost,
}

impl Outcome {
    fn idle(state: &Value) -> Outcome {
        match state.get("stopReason").and_then(Value::as_str) {
            Some("end_turn") => Outcome::Finished,
            Some("cancelled") => Outcome::Stopped,
            Some("error") => {
                let message = state.pointer("/error/message").and_then(Value::as_str);
                let message = single_line(message.unwrap_or_default(), REASON_CHARS);
                Outcome::Failed(match message.is_empty() {
                    true => "The sub-agent failed.".into(),
                    false => message,
                })
            }
            other => Outcome::Ended(other.map(str::to_string)),
        }
    }

    /// The iii status and reason, as the claude-code worker writes them for
    /// its own children: `done`, `stopped` for a stop, `error` with why.
    fn status(&self) -> (&'static str, Option<&str>) {
        match self {
            Outcome::Finished => ("done", None),
            Outcome::Stopped => ("done", Some("stopped")),
            Outcome::Failed(message) => ("error", Some(message)),
            Outcome::Ended(reason) => ("done", reason.as_deref()),
            Outcome::Unknown => ("error", Some(UNKNOWN)),
            Outcome::Lost => ("error", Some(LOST)),
        }
    }

    /// How the child's own transcript closes.
    fn end(&self) -> End {
        match self {
            Outcome::Finished => End::Stop(StopReason::End),
            Outcome::Failed(message) => End::Error(message.clone()),
            Outcome::Ended(reason) => End::Stop(stop_reason(reason.as_deref())),
            Outcome::Stopped | Outcome::Unknown | Outcome::Lost => End::Stop(StopReason::Aborted),
        }
    }

    /// The card's result when the child sent no reply.
    fn line(&self) -> String {
        match self {
            Outcome::Finished => "The sub-agent finished.".into(),
            Outcome::Stopped => "The sub-agent was stopped.".into(),
            Outcome::Failed(message) => format!("The sub-agent failed: {message}"),
            Outcome::Ended(None) => "The sub-agent ended.".into(),
            Outcome::Ended(Some(reason)) => format!("The sub-agent ended ({reason})."),
            Outcome::Unknown => UNKNOWN.into(),
            Outcome::Lost => LOST.into(),
        }
    }
}

struct Transcript {
    mapper: Mapper,
    writer: TranscriptWriter,
}

/// The `agent::subagent` call in the parent's transcript.
struct Card {
    id: String,
    entry_id: String,
    /// The assistant message that holds it, read back once no mapper does.
    message: Option<String>,
    done: bool,
    /// The result text last written.
    text: String,
}

struct Child {
    /// The iii session.
    session_id: String,
    /// The ACP session of its parent; `None` for the conversation's.
    parent: Option<String>,
    depth: u64,
    title: Option<String>,
    description: Option<String>,
    /// The stored session is this worker's: nothing is written otherwise.
    owned: bool,
    /// `None` while not owned, and while an update on its own session is read.
    transcript: Option<Transcript>,
    working: bool,
    card: Option<Card>,
    /// The latest message it sent its parent.
    reply: Option<String>,
    /// The ids of the views of each task it was given that was written.
    tasks: HashSet<String>,
}

/// A `session_message`, as its upserts and chunks built it so far.
#[derive(Default)]
struct Message {
    sender: Option<String>,
    recipient: Option<String>,
    blocks: Vec<Value>,
    /// The id of the other view of the same message: the sender's, seen on
    /// the recipient's session, or the recipient's, seen on the sender's.
    linked: Option<String>,
    /// The text written so far: as a child's task, or as a child's reply in
    /// its own transcript.
    written: Option<String>,
    /// When its text last changed, to pick the latest reply and drop the stalest.
    seq: u64,
}

/// A child whose session could not be made, until an update tries again: it
/// may say neither its title nor its description again.
struct Unannounced {
    /// `session::ensure` itself failed, and may have made it.
    made: bool,
    title: Option<String>,
    description: Option<String>,
}

/// The children of one agent process, by their ACP session id.
pub struct Subagents {
    host: Arc<dyn Host>,
    /// The conversation's iii session.
    session_id: String,
    harness: String,
    batch: Duration,
    /// The conversation's: the children's messages carry it.
    model: String,
    children: HashMap<String, Child>,
    /// By the ACP session they came on (`""`: the conversation's) and id.
    messages: HashMap<(String, String), Message>,
    /// The messages seen so far.
    seen: u64,
    /// The children whose session could not be made yet.
    unannounced: HashMap<String, Unannounced>,
    /// The card results `end` handed a caller that has not called `settled`
    /// yet, with the ACP parent whose transcript holds the card: a caller
    /// cut off before it wrote them leaves them to `lose`.
    unsettled: Vec<(Option<String>, Write)>,
    /// The tool calls that stand for a child, of an agent without the capability.
    launches: Launches,
    /// The children that said something after their end, still to be closed.
    late: HashSet<String>,
}

impl Subagents {
    pub fn new(host: Arc<dyn Host>, session_id: &str, harness: &str, batch: Duration) -> Self {
        Subagents {
            host,
            session_id: session_id.to_string(),
            harness: harness.to_string(),
            batch,
            model: String::new(),
            children: HashMap::new(),
            messages: HashMap::new(),
            seen: 0,
            unannounced: HashMap::new(),
            unsettled: Vec::new(),
            launches: Launches::default(),
            late: HashSet::new(),
        }
    }

    /// With `tagged`, the agent names the sub-agent in each of the sub-agent's updates.
    pub(crate) fn tagged(mut self, tagged: bool) -> Self {
        self.launches.tagged = tagged;
        self
    }

    /// The name of the sub-agent that made the tool call `call`, where the
    /// agent asks about it on the conversation's own session.
    pub(crate) fn maker(&self, call: &str) -> Option<&str> {
        let child = self.children.get(self.launches.maker(call)?)?;
        child.title.as_deref()
    }

    /// An update on the conversation's own session, before anything else
    /// reads it: `None` when it was a tool call that stands for a child, whose
    /// writes for the conversation's transcript are in `writes`. `mapper`
    /// and `turn` are as in `conversation`; `written` is a call that already
    /// has an ordinary card, and `cancelled` a turn being stopped.
    pub async fn launched(
        &mut self,
        update: Value,
        (written, cancelled): (bool, bool),
        turn: Option<&str>,
        mapper: &mut Mapper,
        writes: &mut Vec<Write>,
    ) -> Option<Value> {
        let scope = mapper.id().to_string();
        let updates = match self.launches.read(update, written, &scope, cancelled) {
            Read::Other(update) => return Some(update),
            Read::Nothing => return None,
            Read::Subagent(updates) => updates,
            Read::Step {
                child,
                first,
                update,
            } => {
                if let Some(first) = first {
                    writes.extend(self.conversation(&first, turn, mapper).await);
                }
                self.child(Some(&child), &update, turn).await;
                return None;
            }
            Read::Own { child, update } => {
                let known = self.children.get(&child);
                // Its session could not be made, or is someone else's.
                if known.is_none_or(|c| c.transcript.is_none()) {
                    return Some(update);
                }
                self.child(Some(&child), &update, turn).await;
                if self.children.get(&child).is_some_and(|c| !c.working) {
                    self.late.insert(child);
                }
                return None;
            }
        };
        for update in updates {
            writes.extend(self.conversation(&update, turn, mapper).await);
        }
        None
    }

    /// What children still said after their end is whole: nothing else ends it.
    async fn close_late(&mut self) {
        for id in std::mem::take(&mut self.late) {
            let child = self.children.get_mut(&id).filter(|child| !child.working);
            if let Some(t) = child.and_then(|child| child.transcript.as_mut()) {
                let writes = t.mapper.finish(Outcome::Finished.end());
                t.writer.apply(writes).await;
                t.writer.flush().await;
            }
        }
    }

    /// The turn `turn` is over: the writes for the children that ended with it.
    pub async fn turn_over(&mut self, end: TurnEnd, turn: &str, mapper: &mut Mapper) -> Vec<Write> {
        self.close_late().await;
        let mut writes = Vec::new();
        for update in self.launches.end_turn(end) {
            writes.extend(self.conversation(&update, Some(turn), mapper).await);
        }
        writes
    }

    /// The children's writers too: a child can outlive the turn it began in.
    pub fn set_model(&mut self, model: &str) {
        self.model = model.to_string();
        let children = self.children.values_mut();
        for t in children.filter_map(|c| c.transcript.as_mut()) {
            t.writer.set_model(model);
        }
    }

    /// A child works, so the process must not stop for being idle.
    pub fn working(&self) -> bool {
        self.children.values().any(|c| c.working)
    }

    /// A writer for the conversation's transcript, with entry ids of `id`.
    pub fn writer(&self, id: &str) -> TranscriptWriter {
        self.writer_for(&self.session_id, id)
    }

    fn writer_for(&self, session_id: &str, id: &str) -> TranscriptWriter {
        let host = self.host.clone();
        let mut writer = TranscriptWriter::new(host, session_id, id, &self.harness, self.batch);
        writer.set_model(&self.model);
        writer
    }

    /// A `subagent_update`, `session_message` or `session_message_chunk` on
    /// the conversation's own session. Returns the writes for its
    /// transcript, whose mapper `mapper` is; `turn` is the running turn.
    pub async fn conversation(
        &mut self,
        update: &Value,
        turn: Option<&str>,
        mapper: &mut Mapper,
    ) -> Vec<Write> {
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("subagent_update") => self.subagent(None, update, turn, mapper).await,
            Some("session_message" | "session_message_chunk") => self.message(None, update).await,
            _ => vec![],
        }
    }

    /// An update on another session than the conversation's: a child's own
    /// traffic. Anything else is dropped.
    pub async fn child(&mut self, session: Option<&str>, update: &Value, turn: Option<&str>) {
        let Some(child) = session.and_then(|s| self.children.get_mut(s)) else {
            let kind = update.get("sessionUpdate").and_then(Value::as_str);
            tracing::debug!(session = ?session, kind = ?kind, "dropped an update for a session that is not this conversation's");
            return;
        };
        let Some(mut t) = child.transcript.take() else {
            return;
        };
        let session = session.unwrap_or_default();
        let writes = match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("subagent_update") => {
                self.subagent(Some(session), update, turn, &mut t.mapper)
                    .await
            }
            Some("session_message" | "session_message_chunk") => {
                self.message(Some(session), update).await
            }
            Some(
                "agent_message_chunk"
                | "agent_thought_chunk"
                | "tool_call"
                | "tool_call_update"
                | "plan"
                | "notice"
                | "compaction_update",
            ) => t.mapper.update(update),
            _ => vec![],
        };
        t.writer.apply(writes).await;
        self.settled();
        if let Some(child) = self.children.get_mut(session) {
            child.transcript = Some(t);
        }
    }

    /// The caller wrote the writes `conversation` or `lose` returned.
    pub fn settled(&mut self) {
        self.unsettled.clear();
    }

    /// Writes what the children's writers hold, once a batch has passed.
    pub async fn tick(&mut self) {
        for t in self
            .children
            .values_mut()
            .filter_map(|c| c.transcript.as_mut())
        {
            t.writer.tick().await;
        }
    }

    /// Something waits for the next `tick`.
    pub fn is_pending(&self) -> bool {
        let mut writers = self.children.values().filter_map(|c| c.transcript.as_ref());
        writers.any(|t| t.writer.is_pending())
    }

    /// The process stops: every child still working ends as lost. Returns
    /// the writes for the conversation's transcript, whose mapper `mapper` is.
    pub async fn lose(&mut self, mapper: &mut Mapper) -> Vec<Write> {
        self.close_late().await;
        let working: Vec<String> = self
            .children
            .iter()
            .filter(|(_, c)| c.working)
            .map(|(id, _)| id.clone())
            .collect();
        let mut out = Vec::new();
        // Again, as an append is idempotent: a stop may follow a cut-off write.
        for (parent, write) in self.unsettled.clone() {
            let Some(parent) = parent else {
                out.push(write);
                continue;
            };
            if let Some(mut t) = self.take_transcript(&parent, mapper.id()) {
                t.writer.apply(vec![write]).await;
                t.writer.flush().await;
                if let Some(p) = self.children.get_mut(&parent) {
                    p.transcript = Some(t);
                }
            }
        }
        for id in working {
            let parent = self.children.get(&id).and_then(|c| c.parent.clone());
            let Some(parent) = parent else {
                out.extend(self.end(&id, Outcome::Lost, mapper).await);
                continue;
            };
            // A working child's parent is always this worker's.
            let Some(mut t) = self.take_transcript(&parent, mapper.id()) else {
                continue;
            };
            let writes = self.end(&id, Outcome::Lost, &mut t.mapper).await;
            t.writer.apply(writes).await;
            t.writer.flush().await;
            if let Some(p) = self.children.get_mut(&parent) {
                p.transcript = Some(t);
            }
        }
        out
    }

    /// Takes the transcript of `id`, a child of this worker's; a new one on
    /// its stored session when a call cut off while it held it took it.
    fn take_transcript(&mut self, id: &str, turn: &str) -> Option<Transcript> {
        let child = self.children.get_mut(id).filter(|c| c.owned)?;
        if let Some(t) = child.transcript.take() {
            return Some(t);
        }
        let session_id = child.session_id.clone();
        Some(Transcript {
            mapper: Mapper::new(turn),
            writer: self.writer_for(&session_id, turn),
        })
    }

    /// `parent` describes the child the update names: the first update
    /// announces it, later ones change how it shows and its state.
    async fn subagent(
        &mut self,
        parent: Option<&str>,
        update: &Value,
        turn: Option<&str>,
        mapper: &mut Mapper,
    ) -> Vec<Write> {
        let Some(id) = update.get("sessionId").and_then(Value::as_str) else {
            return vec![];
        };
        if Some(id) == parent {
            return vec![];
        }
        let state = update.get("state").filter(|s| !s.is_null());
        let mut out = Vec::new();
        match self.children.get_mut(id) {
            None => {
                let retried = self.unannounced.contains_key(id);
                // Not kept when its session could not be made: the next
                // update tries again.
                let announced = self.announce(parent, id, update, turn, mapper, &mut out);
                let Some(child) = announced.await else {
                    return out;
                };
                self.children.insert(id.to_string(), child);
                if retried {
                    self.replay_tasks(parent, id).await;
                    out.extend(self.replay_reply(parent, id).await);
                }
            }
            // Only its parent describes a child.
            Some(child) if child.parent.as_deref() != parent || !child.owned => return out,
            Some(child) => {
                if child.describe(update) {
                    patch_meta(self.host.as_ref(), child).await;
                    out.extend(self.retitle(parent, id, mapper).await);
                }
            }
        }
        if !self.children.get(id).is_some_and(|c| c.owned) {
            return out;
        }
        match state.and_then(|s| s.get("state")).and_then(Value::as_str) {
            // Waiting for the person is still work, and an idle child can be
            // given more: it is reopened, its card is not.
            Some("running" | "requires_action") => {
                if let Some(child) = self.children.get_mut(id).filter(|c| !c.working) {
                    child.working = true;
                    // Its card told how the first run ended, and keeps that.
                    child.card = None;
                    // A reply of this run is not the text of the last one.
                    if let Some(t) = &mut child.transcript {
                        t.mapper.forget_text();
                    }
                    set_status(self.host.as_ref(), &child.session_id, "working", None).await;
                }
            }
            Some("idle") => {
                let outcome = Outcome::idle(state.unwrap_or(&Value::Null));
                out.extend(self.end(id, outcome, mapper).await);
            }
            Some("unknown") => out.extend(self.end(id, Outcome::Unknown, mapper).await),
            _ => {}
        }
        out
    }

    /// The card of `id` shows its new title and description: through
    /// `mapper` when it holds the card, else read back from the parent's
    /// transcript.
    async fn retitle(&self, parent: Option<&str>, id: &str, mapper: &mut Mapper) -> Vec<Write> {
        let Some(child) = self.children.get(id) else {
            return vec![];
        };
        let Some(card) = &child.card else {
            return vec![];
        };
        if let Some(writes) = mapper.arguments(&card.id, child.arguments()) {
            return writes;
        }
        let on = match parent {
            None => Some(&self.session_id),
            Some(p) => self.children.get(p).map(|c| &c.session_id),
        };
        match on {
            Some(on) => rewrite_card(self.host.as_ref(), on, card, child.arguments()).await,
            None => vec![],
        }
    }

    /// A new child: its iii session, its status, and its card in the
    /// parent's transcript. A child that is already over when announced (an
    /// earlier one reported again) or whose session existed gets no card,
    /// unless an earlier try failed. `None` when its session could not be made.
    async fn announce(
        &mut self,
        parent: Option<&str>,
        id: &str,
        update: &Value,
        turn: Option<&str>,
        mapper: &mut Mapper,
        out: &mut Vec<Write>,
    ) -> Option<Child> {
        let earlier = self.unannounced.remove(id);
        let up = match parent {
            None => Some((self.session_id.clone(), 0)),
            Some(p) => self
                .children
                .get(p)
                .filter(|c| c.owned)
                .map(|c| (c.session_id.clone(), c.depth)),
        };
        let mut child = Child {
            session_id: child_session_id(&self.session_id, id),
            parent: parent.map(str::to_string),
            depth: up.as_ref().map_or(0, |(_, depth)| depth + 1),
            title: None,
            description: None,
            owned: false,
            transcript: None,
            working: false,
            card: None,
            reply: None,
            tasks: HashSet::new(),
        };
        if let Some(earlier) = &earlier {
            child.title = earlier.title.clone();
            child.description = earlier.description.clone();
        }
        child.describe(update);
        let earlier = earlier.map(|earlier| earlier.made);
        // A child of a session that is not this worker's is not either.
        let Some((parent_session, _)) = up else {
            return Some(child);
        };
        let created = match self.ensure(&child, &parent_session, turn).await {
            Ok(Some(created)) => created,
            Ok(None) => return Some(child),
            Err(made) => {
                // Once ensure may have made the session, a later failed read does not undo that.
                let unannounced = Unannounced {
                    made: made || earlier == Some(true),
                    title: child.title,
                    description: child.description,
                };
                self.unannounced.insert(id.to_string(), unannounced);
                return None;
            }
        };
        // After a failed read only, `created` tells a new child from one reported again.
        let retried = earlier.is_some_and(|made| made || created);
        child.owned = true;
        child.transcript = Some(Transcript {
            mapper: Mapper::new(mapper.id()),
            writer: self.writer_for(&child.session_id, mapper.id()),
        });
        // An agent reports its earlier children again after a load or a
        // resume: an idle one only gets the status it ended with, written
        // by the caller, and an unknown one keeps the stored status.
        // A retry is not a report again: it gets its card, then ends.
        let state = update.pointer("/state/state").and_then(Value::as_str);
        let over = !retried && matches!(state, Some("idle" | "unknown"));
        child.working = retried || state != Some("unknown");
        if !over {
            set_status(self.host.as_ref(), &child.session_id, "working", None).await;
        }
        // An earlier try may have made the session, then timed out.
        if (created || retried) && !over {
            let card = format!("subagent_{}", child.session_id);
            let writes = mapper.attach(&card, SUBAGENT, child.arguments());
            let message = writes.iter().find_map(|w| match w {
                Write::OpenAssistant { entry_id, .. } | Write::Stream { entry_id, .. } => {
                    Some(entry_id.clone())
                }
                _ => None,
            });
            out.extend(writes);
            child.card = Some(Card {
                entry_id: mapper.result_entry(&card),
                id: card,
                message,
                done: false,
                text: String::new(),
            });
        }
        Some(child)
    }

    /// `session::ensure` for the child: `Ok(Some(created))` when the stored
    /// session is this worker's child of `parent`, `Ok(None)` when it is
    /// another one's or `parent` is gone, `Err(made)` when a call failed,
    /// `made` when it was `session::ensure`, which may have made it.
    async fn ensure(
        &self,
        child: &Child,
        parent: &str,
        turn: Option<&str>,
    ) -> Result<Option<bool>, bool> {
        let session_id = &child.session_id;
        // A conversation deleted while its agent works gets no new child,
        // which would be left with no parent to be deleted with.
        let get = json!({"session_id": parent});
        match self.host.call("session::get", get, WRITE_TIMEOUT_MS).await {
            Ok(Value::Null) => {
                tracing::debug!(%session_id, %parent, "a sub-agent's parent session is gone; nothing is written for it");
                return Ok(None);
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%session_id, %error, "could not read a sub-agent's parent session; its next update tries again");
                return Err(false);
            }
        }
        let name = child.name();
        let mut metadata = json!({
            "agent": self.harness,
            "parent_session_id": parent,
            "depth": child.depth,
            "spawned_by": "agent",
            "subagent_display": {"name": single_line(&name, NAME_CHARS), "icon": "agent"},
            // A typed message would start an iii turn in it: the agent runs it.
            "read_only": true,
        });
        if let Some(turn) = turn {
            metadata["parent_turn_id"] = json!(turn);
        }
        let mut payload = json!({
            "session_id": child.session_id,
            "title": single_line(&name, TITLE_CHARS),
            "metadata": metadata,
        });
        if let Some(description) = &child.description {
            payload["description"] = json!(description);
        }
        let answer = self
            .host
            .call("session::ensure", payload, WRITE_TIMEOUT_MS)
            .await;
        match answer {
            // The stored metadata, not the call's success, says whose it is.
            Ok(answer) => {
                let stored = &answer["meta"]["metadata"];
                if stored["agent"] == self.harness && stored["parent_session_id"] == parent {
                    return Ok(Some(answer["created"] == true));
                }
                tracing::warn!(%session_id, "a sub-agent's session belongs to someone else; nothing is written to it");
                Ok(None)
            }
            Err(error) => {
                tracing::warn!(%session_id, %error, "could not create a sub-agent's session; its next update tries again");
                Err(true)
            }
        }
    }

    /// The tasks `id` was given while it was not known, kept unwritten until now.
    async fn replay_tasks(&mut self, parent: Option<&str>, id: &str) {
        let on = parent.unwrap_or_default();
        let given = self.messages.iter().filter(|((key, _), m)| {
            key == on && m.recipient.as_deref() == Some(id) && m.written.is_none()
        });
        let mut given: Vec<(u64, String)> =
            given.map(|((_, mid), m)| (m.seq, mid.clone())).collect();
        given.sort();
        for (_, message_id) in given {
            let replay = json!({"sessionUpdate": "session_message", "messageId": message_id});
            // It goes to the child's own transcript.
            self.message(parent, &replay).await;
        }
    }

    /// The latest reply `id` sent its parent while it was not known, kept
    /// unwritten until now: written as a known child's is.
    async fn replay_reply(&mut self, parent: Option<&str>, id: &str) -> Vec<Write> {
        let on = parent.unwrap_or_default();
        let replies = self.messages.iter().filter(|((key, _), m)| {
            key == on && m.sender.as_deref() == Some(id) && !text_of(&m.blocks).is_empty()
        });
        let Some(latest) = replies
            .max_by_key(|(_, m)| m.seq)
            .map(|((_, mid), _)| mid.clone())
        else {
            return vec![];
        };
        // Filed as a task while its sender was not known: written again as its reply.
        if let Some(m) = self.messages.get_mut(&(on.to_string(), latest.clone())) {
            m.written = None;
        }
        let replay = json!({"sessionUpdate": "session_message", "messageId": latest});
        self.message(parent, &replay).await
    }

    /// The child `id` ended: its transcript closes, then its status, then
    /// its card gets its result once. Returns the writes for the parent's
    /// transcript, whose mapper `mapper` is.
    async fn end(&mut self, id: &str, outcome: Outcome, mapper: &mut Mapper) -> Vec<Write> {
        let host = self.host.clone();
        let Some(child) = self.children.get_mut(id).filter(|c| c.working) else {
            return vec![];
        };
        // Its task and its replies are written; a reply sent later comes whole.
        let mine = |s: &Option<String>| s.as_deref() == Some(id);
        self.messages
            .retain(|(on, _), m| on != id && !mine(&m.sender) && !mine(&m.recipient));
        if let Some(t) = &mut child.transcript {
            let writes = t.mapper.finish(outcome.end());
            t.writer.apply(writes).await;
            t.writer.flush().await;
        }
        let (status, reason) = outcome.status();
        set_status(host.as_ref(), &child.session_id, status, reason).await;
        // Only now: an end cut off before its status is written must run again.
        child.working = false;
        let Some(card) = child.card.as_mut().filter(|c| !c.done) else {
            return vec![];
        };
        card.done = true;
        card.text = child.reply.clone().unwrap_or_else(|| outcome.line());
        let content = vec![text(&card.text)];
        // Lost and unknown too: the card must not say finished.
        let failed = outcome.status().0 == "error";
        let settled = mapper.settle(&card.id, content.clone(), failed);
        // Written in an earlier turn's transcript: its result goes on its own.
        let writes = settled.unwrap_or_else(|| {
            vec![Write::AppendResult {
                entry_id: card.entry_id.clone(),
                call_id: card.id.clone(),
                function_id: SUBAGENT.into(),
                content,
                details: Value::Null,
                is_error: failed,
            }]
        });
        let parent = &child.parent;
        let results = writes
            .iter()
            .filter(|w| matches!(w, Write::AppendResult { .. }));
        let results = results.map(|w| (parent.clone(), w.clone()));
        self.unsettled.extend(results);
        writes
    }

    /// A `session_message` upsert or chunk on `on` (`None`: the
    /// conversation's session). One whose sender is a child of `on` is that
    /// child's reply: its card shows it, and its own transcript ends with it.
    /// One to a child from another session is the task it was given, a user
    /// message in its transcript: seen on the child's own session (the
    /// recipient's view) or on its parent's (the sender's view), whichever
    /// comes first with text. Returns the writes for `on`'s transcript.
    async fn message(&mut self, on: Option<&str>, update: &Value) -> Vec<Write> {
        let Some(message_id) = update.get("messageId").and_then(Value::as_str) else {
            return vec![];
        };
        let key = (on.unwrap_or_default().to_string(), message_id.to_string());
        if !self.messages.contains_key(&key) && self.messages.len() >= MESSAGES {
            let oldest = self.messages.iter().min_by_key(|(_, m)| m.seq);
            if let Some(oldest) = oldest.map(|(k, _)| k.clone()) {
                self.messages.remove(&oldest);
            }
        }
        self.seen += 1;
        let seq = self.seen;
        let m = self.messages.entry(key).or_insert_with(|| Message {
            seq,
            ..Message::default()
        });
        let before = text_of(&m.blocks);
        if update["sessionUpdate"] == "session_message" {
            if let Some(sender) = update.get("senderSessionId") {
                m.sender = sender.as_str().map(str::to_string);
            }
            if let Some(recipient) = update.get("recipientSessionId") {
                m.recipient = recipient.as_str().map(str::to_string);
            }
            if let Some(content) = update.get("content") {
                m.blocks = content.as_array().cloned().unwrap_or_default();
            }
            for link in ["senderMessageId", "recipientMessageId"] {
                if let Some(id) = update.get(link).and_then(Value::as_str) {
                    m.linked = Some(id.to_string());
                }
            }
        } else if let Some(block) = update.get("content").filter(|c| !c.is_null()) {
            m.blocks.push(block.clone());
        }
        let said = text_of(&m.blocks);
        if said.is_empty() || m.written.as_deref() == Some(said.as_str()) {
            return vec![];
        }
        // A resent upsert does not make an older reply the latest.
        if said != before {
            m.seq = seq;
        }
        // An upsert with content holds the whole text; chunks may hold only its start.
        let whole = update["sessionUpdate"] == "session_message" && update.get("content").is_some();
        // The message id is stable, so a replay or a restart writes it once.
        let entry_id = format!("e_msg_{}", sanitize(message_id));
        let content = vec![text(&said)];
        // Checked first: a nested child's reply is addressed to its parent,
        // on the parent's own session.
        let sender = m.sender.as_deref();
        let replying = sender.and_then(|s| self.children.get_mut(s));
        if let Some(child) = replying.filter(|c| c.owned && c.parent.as_deref() == on) {
            child.reply = Some(said.clone());
            // An agent may send a child's answer only as its reply; Codex
            // also sends it as the child's own text, which is not written twice.
            if let Some(t) = &mut child.transcript {
                let close = Write::CloseAssistant {
                    entry_id: entry_id.clone(),
                    content: content.clone(),
                    stop_reason: StopReason::End,
                };
                let (last, reply) = (t.mapper.last_text().trim(), said.trim());
                // shortcut: a reply in chunks that ends as a strict start of the child's text stays unwritten here (its card shows it); write it in `end` if that turns up.
                let repeated = match whole {
                    true => last == reply,
                    false => last.starts_with(reply),
                };
                let writes = match m.written {
                    Some(_) => vec![close],
                    None if repeated => vec![],
                    None => vec![Write::OpenAssistant { entry_id, content }, close],
                };
                if !writes.is_empty() {
                    m.written = Some(said.clone());
                }
                t.writer.apply(writes).await;
            }
            // A reply after the end replaces the line that said how it ended.
            return match child.card.as_mut() {
                Some(card) if card.done && card.text != said => {
                    card.text = said;
                    vec![Write::UpdateResult {
                        entry_id: card.entry_id.clone(),
                        content: vec![text(&card.text)],
                    }]
                }
                _ => vec![],
            };
        }
        let recipient = m.recipient.as_deref();
        let Some(child) = recipient.and_then(|r| self.children.get_mut(r)) else {
            return vec![];
        };
        let own = on.is_some() && recipient == on;
        if !child.owned || (!own && child.parent.as_deref() != on) {
            return vec![];
        }
        // The other view of the same message came first and wrote it.
        let ids = [Some(message_id), m.linked.as_deref()];
        let ids = ids.into_iter().flatten().map(str::to_string);
        if m.written.is_none() && ids.clone().any(|id| child.tasks.contains(&id)) {
            child.tasks.extend(ids);
            return vec![];
        }
        child.tasks.extend(ids);
        let write = match m.written.is_some() {
            true => Write::UpdateResult { entry_id, content },
            false => Write::User { entry_id, content },
        };
        m.written = Some(said);
        if own {
            return vec![write];
        }
        if let Some(t) = &mut child.transcript {
            t.writer.apply(vec![write]).await;
        }
        vec![]
    }
}

impl Child {
    /// Takes the title and description the update carries; `null` clears
    /// one. Whether either changed.
    fn describe(&mut self, update: &Value) -> bool {
        let mut changed = false;
        for (key, field) in [
            ("title", &mut self.title),
            ("description", &mut self.description),
        ] {
            if let Some(value) = update.get(key) {
                let value = value.as_str().filter(|v| !v.trim().is_empty());
                let value = value.map(str::to_string);
                changed |= *field != value;
                *field = value;
            }
        }
        changed
    }

    fn name(&self) -> String {
        let name = self.title.as_deref().or(self.description.as_deref());
        name.unwrap_or("Sub-agent").to_string()
    }

    /// The card's arguments.
    fn arguments(&self) -> Value {
        json!({"title": self.name(), "description": self.description, "session_id": self.session_id})
    }
}

async fn patch_meta(host: &dyn Host, child: &Child) {
    let name = child.name();
    let payload = json!({
        "session_id": child.session_id,
        "title": single_line(&name, TITLE_CHARS),
        "description": child.description.clone().unwrap_or_default(),
        "set": {"subagent_display": {"name": single_line(&name, NAME_CHARS), "icon": "agent"}},
    });
    if let Err(error) = host
        .call("session::patch-meta", payload, WRITE_TIMEOUT_MS)
        .await
    {
        let session_id = &child.session_id;
        tracing::warn!(%session_id, %error, "could not retitle a sub-agent's session");
    }
}

/// The card's message, read back from `session` and rewritten with new
/// `arguments`: no mapper holds it any more (an earlier turn wrote it, or
/// its child ended).
async fn rewrite_card(host: &dyn Host, session: &str, card: &Card, arguments: Value) -> Vec<Write> {
    let Some(entry_id) = &card.message else {
        return vec![];
    };
    let payload = json!({"session_id": session, "entry_id": entry_id});
    let message = match host
        .call("session::get-message", payload, WRITE_TIMEOUT_MS)
        .await
    {
        Ok(answer) => answer["entry"]["message"].clone(),
        Err(error) => {
            tracing::warn!(%session, %entry_id, %error, "could not read a sub-agent's card to retitle it");
            return vec![];
        }
    };
    let stop_reason = serde_json::from_value(message["stop_reason"].clone());
    let (Ok(stop_reason), Some(mut content)) =
        (stop_reason, message["content"].as_array().cloned())
    else {
        return vec![];
    };
    let block = content
        .iter_mut()
        .find(|b| b["type"] == "function_call" && b["id"] == card.id.as_str());
    let Some(block) = block else {
        return vec![];
    };
    block["arguments"] = arguments;
    vec![Write::Rewrite {
        entry_id: entry_id.clone(),
        content,
        stop_reason,
    }]
}

/// Retried a few times, like the claude-code worker's terminal statuses.
async fn set_status(host: &dyn Host, session_id: &str, status: &str, reason: Option<&str>) {
    let mut payload = json!({"session_id": session_id, "status": status});
    if let Some(reason) = reason {
        payload["reason"] = json!(reason);
    }
    for attempt in 1..=STATUS_ATTEMPTS {
        match host
            .call("session::set-status", payload.clone(), WRITE_TIMEOUT_MS)
            .await
        {
            Ok(_) => return,
            Err(_) if attempt < STATUS_ATTEMPTS => tokio::time::sleep(STATUS_BACKOFF).await,
            Err(error) => {
                tracing::warn!(%session_id, %status, %error, "could not write a sub-agent's status");
            }
        }
    }
}

fn text(t: &str) -> Value {
    json!({"type": "text", "text": t})
}

/// The text blocks of ACP content, joined.
fn text_of(blocks: &[Value]) -> String {
    let texts = blocks.iter().filter(|b| b["type"] == "text");
    texts.filter_map(|b| b["text"].as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{FunctionDef, Handler, Registration};

    struct NoHost;

    #[async_trait::async_trait]
    impl Host for NoHost {
        fn register(&self, _: &FunctionDef, _: Handler) -> Box<dyn Registration> {
            unreachable!("nothing registers")
        }
        async fn call(&self, _: &str, _: Value, _: u64) -> Result<Value, String> {
            Err("no engine".into())
        }
    }

    #[tokio::test]
    async fn messages_no_child_takes_are_capped_oldest_first() {
        let mut s = Subagents::new(Arc::new(NoHost), "s1", "acp", Duration::ZERO);
        for n in 0..=MESSAGES {
            let update = json!({"sessionUpdate": "session_message", "messageId": format!("m{n}"),
                                "senderSessionId": "stranger", "content": [{"type": "text", "text": "hi"}]});
            assert!(s.message(None, &update).await.is_empty());
        }
        assert_eq!(s.messages.len(), MESSAGES);
        assert!(!s.messages.contains_key(&(String::new(), "m0".into())));
        assert!(
            s.messages
                .contains_key(&(String::new(), format!("m{MESSAGES}")))
        );
    }

    #[test]
    fn a_child_session_id_is_stable_and_in_session_managers_style() {
        let id = child_session_id("s1", "agent-1");
        assert_eq!(id, child_session_id("s1", "agent-1"));
        assert_ne!(id, child_session_id("s2", "agent-1"));
        assert_ne!(id, child_session_id("s1", "agent-2"));
        assert_eq!(id.len(), 34);
        assert!(id.starts_with("s_"));
        assert!(id[2..].chars().all(|c| c.is_ascii_hexdigit()));
    }
}
