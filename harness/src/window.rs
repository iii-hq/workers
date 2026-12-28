//! The model-facing message window, derived from the durable log alone so
//! every step replays exactly the prefix earlier steps sent.
//!
//! Claude models that bind thinking to the conversation prefix (Opus 5.5,
//! Sonnet 5.5, Haiku 5.5, Fable 5.1) invalidate every later thinking block when an earlier message
//! changes, moves, or disappears between requests; every provider's prompt
//! cache loses the same prefix. So nothing the harness shows the model is
//! ephemeral:
//!
//! - text the harness or a pre_generate hook adds for one step (contract
//!   notices, the discovery hint, memory recall, runtime-context changes) is
//!   persisted as a [`MODEL_NOTICE`] custom entry at the position it was sent
//!   and replayed there as a user message on every later step;
//! - a user message that arrived while a reply was generating is shown after
//!   that reply, and the move is persisted as a [`MESSAGE_ORDER`] entry so
//!   every later window keeps it there.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::clients::session::LoadedEntry;
use crate::types::attachment_names::FileNames;
use crate::types::content::ContentBlock;
use crate::types::message::{
    AgentMessage, AssistantMessage, FunctionResultMessage, UserMessage, UserRoleTag,
};

/// Custom entry: text the model was shown at this position (data:
/// `{kind, text, message}`), replayed as a user message.
pub const MODEL_NOTICE: &str = "model_notice";
/// Custom entry: `{after, moved}` — show the `moved` message entries right
/// after the `after` entry.
pub const MESSAGE_ORDER: &str = "message_order";

/// Custom entry: the runtime context first rendered into the session's
/// system prompt (`{aid}`); every later step renders the same bytes.
pub const RUNTIME_CONTEXT: &str = "runtime_context";

/// The aid of the first [`RUNTIME_CONTEXT`] entry on the path, if any.
pub fn frozen_runtime_context(entries: &[LoadedEntry]) -> Option<String> {
    entries
        .iter()
        .filter_map(|e| e.custom.as_ref())
        .find(|c| c.custom_type == RUNTIME_CONTEXT)?
        .data
        .get("aid")?
        .as_str()
        .map(str::to_string)
}

/// Models that bind each thinking block to the exact prefix it was produced
/// under (Claude Opus 5.5, Sonnet 5.5, Haiku 5.5, Fable 5.1; Mythos 5.1 does
/// not run the check): rewriting earlier history — pruning aged function
/// results included — drops their reasoning.
// ponytail: hardcoded ids; catalog capability flag when the next binding model ships
pub fn binds_thinking(model: &str) -> bool {
    [
        "claude-opus-5-5",
        "claude-sonnet-5-5",
        "claude-haiku-5-5",
        "claude-fable-5-1",
    ]
    .iter()
    .any(|m| model.contains(m))
}

/// Models whose thinking logged before a compaction must not be replayed:
/// binding models drop it (see [`binds_thinking`]); Codex models replay
/// encrypted reasoning, which the Codex CLI also drops at compaction. Unlike
/// `binds_thinking`, this does not turn pruning off.
pub fn strips_thinking_at_compaction(model: &str) -> bool {
    binds_thinking(model) || model.contains("codex/")
}

/// A compaction puts the summary in the system prompt and drops the head, so
/// on a model that strips thinking at compaction
/// ([`strips_thinking_at_compaction`]) every thinking block logged before the compaction
/// record — the kept tail's included — was signed over a prefix that is
/// gone: the API drops it and every block after it, on every later request.
/// Strip those blocks (text and calls stay), the same bytes on every step,
/// so reasoning produced after the compaction stays valid.
pub fn strip_thinking_logged_before(window: &mut Window, before: &[LoadedEntry]) {
    let stale: HashSet<&str> = before.iter().map(|e| e.entry_id.as_str()).collect();
    for (id, message) in &mut window.candidate {
        if stale.contains(id.as_str()) {
            message.strip_thinking();
        }
    }
}

/// A reorder decision, persisted as a [`MESSAGE_ORDER`] entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageOrder {
    pub after: String,
    pub moved: Vec<String>,
}

impl MessageOrder {
    pub fn to_data(&self) -> Value {
        json!({ "after": self.after, "moved": self.moved })
    }

    fn from_data(data: &Value) -> Option<Self> {
        let after = data.get("after")?.as_str()?.to_string();
        let moved = data
            .get("moved")?
            .as_array()?
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect::<Vec<_>>();
        (!moved.is_empty()).then_some(Self { after, moved })
    }
}

/// The data of a [`MODEL_NOTICE`] entry for `message` (a user-role message
/// value as sent to the model). `text` is its text, for readers of the log.
pub fn notice_data(kind: &str, message: &Value) -> Value {
    let text = message
        .get("content")
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    json!({ "kind": kind, "text": text, "message": message })
}

/// The user message a [`MODEL_NOTICE`] entry replays: the stored message,
/// else its text.
fn notice_message(data: &Value) -> Option<AgentMessage> {
    if let Some(mut message) = data.get("message").cloned() {
        // A hook-appended message may omit the timestamp the type requires.
        if let Some(object) = message.as_object_mut() {
            object.entry("timestamp").or_insert(json!(0));
        }
        if let Ok(parsed @ AgentMessage::User(_)) = serde_json::from_value(message) {
            return Some(parsed);
        }
    }
    let text = data.get("text")?.as_str().filter(|t| !t.is_empty())?;
    Some(AgentMessage::User(UserMessage {
        role: UserRoleTag::User,
        content: vec![ContentBlock::text(text)],
        timestamp: 0,
    }))
}

/// `message` exactly as every later step replays it.
pub fn replayed(message: &Value) -> Option<Value> {
    serde_json::to_value(notice_message(&notice_data("", message))?).ok()
}

/// The [`MODEL_NOTICE`] kind of what the `post_session_start` hook said.
pub const SESSION_START_NOTICE_KIND: &str = "session-start";

/// Whether the model was never asked on this path: it holds no reply (an empty
/// one is stored before the first request) and nothing the
/// `post_session_start` hook said, which an earlier attempt may have stored.
pub fn session_starts(entries: &[LoadedEntry]) -> bool {
    !entries.iter().any(|e| {
        matches!(e.message, Some(AgentMessage::Assistant(_)))
            || e.custom.as_ref().is_some_and(|c| {
                c.custom_type == MODEL_NOTICE
                    && c.data.get("kind").and_then(Value::as_str) == Some(SESSION_START_NOTICE_KIND)
            })
    })
}

/// The [`MODEL_NOTICE`] kind of what the `post_folder_opened` hook said.
pub const FOLDER_OPENED_NOTICE_KIND: &str = "folder-opened";

/// The most the hooks of one such point may tell the model together, in
/// characters.
const SESSION_START_CHARS: usize = 10_000;

/// What the `post_session_start` hooks said ([`hook_note`]).
pub fn session_start_text(messages: &[Value]) -> Option<String> {
    hook_note(messages, "at the session's start")
}

/// What the `post_folder_opened` hooks said ([`hook_note`]).
pub fn folder_opened_text(messages: &[Value]) -> Option<String> {
    hook_note(messages, "that set this folder up")
}

/// What the hooks of a point said, under a line that names its source: the model reads it as a user message. Its text only, cut to
/// [`SESSION_START_CHARS`]. It stays in the conversation, so an empty block, a
/// stray call or a whole build log would fail this turn and every later one.
fn hook_note(messages: &[Value], which: &str) -> Option<String> {
    let texts = messages.iter().filter_map(|message| {
        let data = notice_data("", &replayed(message)?);
        let text = data["text"].as_str()?.trim();
        (!text.is_empty()).then(|| text.to_string())
    });
    let said = texts.collect::<Vec<_>>().join("\n\n");
    if said.is_empty() {
        return None;
    }
    let kept = crate::functions::observer_deliver::truncate_chars(&said, SESSION_START_CHARS);
    if kept != said {
        tracing::warn!("cut what the hooks {which} said to {SESSION_START_CHARS} characters");
    }
    Some(format!(
        "NOTE from a hook {which}, not from the person:\n{kept}"
    ))
}

/// The latest [`MODEL_NOTICE`] text of `kind` still in `window`, if any: a
/// notice a compaction summarized away no longer tells the model anything.
pub fn latest_notice_text<'a>(
    entries: &'a [LoadedEntry],
    window: &Window,
    kind: &str,
) -> Option<&'a str> {
    entries
        .iter()
        .rev()
        .filter_map(|e| Some((e.entry_id.as_str(), e.custom.as_ref()?)))
        .filter(|(_, c)| {
            c.custom_type == MODEL_NOTICE
                && c.data.get("kind").and_then(Value::as_str) == Some(kind)
        })
        .find(|(id, _)| window.candidate.iter().any(|(shown, _)| shown == id))
        .and_then(|(_, c)| c.data.get("text").and_then(Value::as_str))
}

/// A non-error FunctionResult for `function_id` in the window whose assistant
/// FunctionCall (matched by call id) is in the window too. Matches the result,
/// not the call block: in agent-call mode the block's function id is the wrapper.
pub fn holds_successful_call(window: &Window, function_id: &str) -> bool {
    let calls: HashSet<&str> = window
        .candidate
        .iter()
        .filter_map(|(_, m)| match m {
            AgentMessage::Assistant(a) => Some(&a.content),
            _ => None,
        })
        .flatten()
        .filter_map(|b| match b {
            ContentBlock::FunctionCall { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    window.candidate.iter().any(|(_, m)| {
        matches!(m, AgentMessage::FunctionResult(r)
            if r.function_id == function_id && !r.is_error
                && calls.contains(r.function_call_id.as_str()))
    })
}

/// A non-error FunctionResult for `function_id` anywhere in the loaded log.
pub fn log_holds_successful_result(entries: &[LoadedEntry], function_id: &str) -> bool {
    entries.iter().any(|e| {
        matches!(&e.message, Some(AgentMessage::FunctionResult(r))
            if r.function_id == function_id && !r.is_error)
    })
}

pub struct Window {
    /// `(entry_id, message)` in the order the model sees them.
    pub candidate: Vec<(String, AgentMessage)>,
    /// A move decided on this step; persist it before the request goes out.
    pub new_order: Option<MessageOrder>,
}

/// Where messages that arrived while the last reply generated belong: after
/// that reply (no calls) or after its last result once every call has one.
/// `None` while calls still wait for results — a message between a call and
/// its result is a shape providers reject.
fn move_anchor(list: &[(String, AgentMessage)]) -> Option<usize> {
    let last = list
        .iter()
        .rposition(|(_, m)| !matches!(m, AgentMessage::User(_)))?;
    let reply = list[..=last]
        .iter()
        .rposition(|(_, m)| matches!(m, AgentMessage::Assistant(_)))?;
    let AgentMessage::Assistant(a) = &list[reply].1 else {
        return None;
    };
    let answered: HashSet<&str> = list[reply + 1..=last]
        .iter()
        .filter_map(|(_, m)| match m {
            AgentMessage::FunctionResult(r) => Some(r.function_call_id.as_str()),
            _ => None,
        })
        .collect();
    let complete = a.content.iter().all(|b| match b {
        ContentBlock::FunctionCall { id, .. } => answered.contains(id.as_str()),
        _ => true,
    });
    (last > 0 && complete).then_some(last)
}

/// Build the window of `session_id`: every message entry (and replayed notice)
/// in log order, `file` references rewritten as `<attachment>` blocks that
/// name `session::read-attachment` for this session and their names in place
/// of their tokens (`known`: those named before the window, from its
/// compaction record), every persisted [`MESSAGE_ORDER`] applied —
/// the order the model saw them in — then cut at `tail_start` (compaction
/// records its tail in that same order). User messages logged after
/// `prev_watermark` (while the last reply generated) but before that reply or
/// its results move after them in a new order: the model answered without
/// seeing them, its thinking is bound to the prefix it saw, and the request
/// must end with the user. `own_reply`, the entry this step's generation
/// writes, is not shown while none of its calls has a logged result: on a
/// redelivered step it holds the dead attempt's stale reply, which this
/// generation overwrites. A reply whose calls already ran stays, so the model
/// sees what executed instead of re-issuing it (the turn loop replays such a
/// step instead of generating it).
pub fn build(
    session_id: &str,
    entries: &[LoadedEntry],
    window_start: usize,
    known: &FileNames,
    prev_watermark: Option<&str>,
    own_reply: Option<&str>,
) -> Window {
    let mut orders: Vec<MessageOrder> = Vec::new();
    let mut list: Vec<(String, AgentMessage)> = Vec::new();
    // Log position of every model-facing entry, for the window cut.
    let mut logged_at: HashMap<String, usize> = HashMap::new();
    // Real user messages logged after the previous step's watermark.
    let mut arrived: HashSet<&str> = HashSet::new();
    let mut past_watermark = false;
    let own_reply = own_reply.filter(|own| !dispatched(entries, own));

    for (index, entry) in entries.iter().enumerate() {
        let model_message = match (&entry.message, &entry.custom) {
            _ if own_reply == Some(entry.entry_id.as_str()) => None,
            (Some(AgentMessage::Custom(_)), _) => None,
            // Failed generations can leave a blank streamed entry. Keep it in
            // the log for accounting and retry with the original model input.
            (Some(AgentMessage::Assistant(reply)), _) if !reply.has_content() => None,
            // A reply cut while reasoning is not resent: most adapters drop it,
            // provider-llamacpp's would send an empty assistant row.
            (Some(AgentMessage::Assistant(reply)), _) if reply.cut_before_reply() => None,
            (Some(message), _) => {
                if past_watermark && matches!(message, AgentMessage::User(_)) {
                    arrived.insert(entry.entry_id.as_str());
                }
                Some(message.clone())
            }
            (None, Some(custom)) if custom.custom_type == MODEL_NOTICE => {
                notice_message(&custom.data)
            }
            (None, Some(custom)) if custom.custom_type == MESSAGE_ORDER => {
                // An order moves messages logged before it (the harness
                // writes it after them). Ids it names further down the path
                // are left alone, so a read that starts after the order
                // never needs it (crate::context_path).
                orders.extend(
                    MessageOrder::from_data(&custom.data)
                        .filter(|order| logged_at.contains_key(&order.after))
                        .map(|mut order| {
                            order.moved.retain(|id| logged_at.contains_key(id));
                            order
                        }),
                );
                None
            }
            _ => None,
        };
        if let Some(message) = model_message {
            logged_at.insert(entry.entry_id.clone(), index);
            list.push((entry.entry_id.clone(), message));
        }
        if prev_watermark == Some(entry.entry_id.as_str()) {
            past_watermark = true;
        }
    }

    for order in &orders {
        apply_order(&mut list, order);
    }
    // Cut in model order: a compaction tail id names a model-order position
    // (messages a recorded order moved past it stay with it); a window that
    // opens on a non-message entry (after a record) starts at the first
    // message logged from there on.
    let start = entries
        .get(window_start)
        .and_then(|first| list.iter().position(|(id, _)| *id == first.entry_id))
        .or_else(|| {
            list.iter()
                .position(|(id, _)| logged_at[id] >= window_start)
        })
        .unwrap_or(list.len());
    list.drain(..start);

    let new_order = move_anchor(&list).and_then(|anchor| {
        // Never move the window's opening message: it starts with the user.
        let moved: Vec<String> = list[1..anchor]
            .iter()
            .filter(|(id, _)| arrived.contains(id.as_str()))
            .map(|(id, _)| id.clone())
            .collect();
        (!moved.is_empty()).then(|| MessageOrder {
            after: list[anchor].0.clone(),
            moved,
        })
    });
    if let Some(order) = &new_order {
        apply_order(&mut list, order);
    }
    // In the order the model sees them, so that a message reads the same in
    // every window it is in ([`files_before`]).
    let mut files = known.clone();
    for (id, message) in &mut list {
        match &entries[logged_at[id]].message {
            // Each stored file becomes an <attachment> block that names the
            // read call; persisted entries keep the refs.
            Some(logged) => {
                message.strip_file_blocks(Some(session_id), &files);
                files.remember(logged.content());
            }
            // A notice goes as it was first sent. Its files have names too.
            None => files.remember(message.content()),
        }
    }
    Window {
        candidate: list,
        new_order,
    }
}

/// The files named before `tail` in the window `candidate` of `entries`, which
/// opened with `known`; all of them when `tail` is not in it. A compaction
/// that keeps the window from `tail` on records them for the next one, where
/// the messages it keeps have to read as the model was sent them.
pub fn files_before(
    tail: Option<&str>,
    entries: &[LoadedEntry],
    candidate: &[(String, AgentMessage)],
    known: &FileNames,
) -> FileNames {
    let logged: HashMap<&str, &AgentMessage> = entries
        .iter()
        .filter_map(|entry| Some((entry.entry_id.as_str(), entry.message.as_ref()?)))
        .collect();
    let mut files = known.clone();
    candidate
        .iter()
        .take_while(|(id, _)| Some(id.as_str()) != tail)
        // A notice is in the window as it is in the log.
        .map(|(id, message)| logged.get(id.as_str()).copied().unwrap_or(message))
        .for_each(|message| files.remember(message.content()));
    files
}

/// The marks in the origin of a user message that a turn wrote to itself: a
/// skills update, a rejected result's nudge, a cut reply's.
const OWN_MESSAGE_MARKS: [&str; 3] = ["skill_update", "validation", "resume"];

/// Where `candidate` has user messages that nobody sent: notices, and what a
/// turn wrote to itself. Each goes on with the exchange it is in, so no
/// compaction takes one for the start of the last exchange. A sub-agent's
/// report or an observer's notification does begin one: it was sent to the
/// agent, and wakes it.
pub fn notice_indices(entries: &[LoadedEntry], candidate: &[(String, AgentMessage)]) -> Vec<usize> {
    let nobodys: HashSet<&str> = entries
        .iter()
        .filter(|entry| {
            let origin = entry.origin.as_ref();
            entry.message.is_none()
                || OWN_MESSAGE_MARKS
                    .iter()
                    .any(|mark| origin.is_some_and(|origin| origin[*mark] == true))
        })
        .map(|entry| entry.entry_id.as_str())
        .collect();
    (0..candidate.len())
        .filter(|&index| nobodys.contains(candidate[index].0.as_str()))
        .collect()
}

/// Whether a call in entry `id`'s assistant message has a result logged after
/// it (call ids can repeat across replies, so an earlier one never counts).
pub(crate) fn dispatched(entries: &[LoadedEntry], id: &str) -> bool {
    logged_results(entries, id).is_some_and(|(_, _, results)| !results.is_empty())
}

/// An assistant entry's log position, its message, and the first result (with
/// its entry id) logged after it for each of its calls.
pub(crate) type LoggedResults<'a> = (
    usize,
    &'a AssistantMessage,
    Vec<(&'a str, &'a FunctionResultMessage)>,
);

/// Entry `id`'s [`LoggedResults`], when it is an assistant message.
pub(crate) fn logged_results<'a>(
    entries: &'a [LoadedEntry],
    id: &str,
) -> Option<LoggedResults<'a>> {
    let at = entries.iter().position(|e| e.entry_id == id)?;
    let Some(AgentMessage::Assistant(reply)) = &entries[at].message else {
        return None;
    };
    let mut calls: HashSet<&str> = reply
        .content
        .iter()
        .filter_map(|b| match b {
            ContentBlock::FunctionCall { id, .. } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let results = entries[at + 1..]
        .iter()
        .filter_map(|e| match &e.message {
            Some(AgentMessage::FunctionResult(r)) if calls.remove(r.function_call_id.as_str()) => {
                Some((e.entry_id.as_str(), r))
            }
            _ => None,
        })
        .collect();
    Some((at, reply, results))
}

/// The notices this step still has to send. Once the step's own reply entry
/// exists its request went out with every notice it persisted (the window
/// replays them), so none. Before that the request never went out: a notice
/// an earlier attempt persisted is already in the window, so only the ones it
/// left out are sent (the per-notice appends are not atomic).
pub fn unsent_notices(
    entries: &[LoadedEntry],
    own_reply: &str,
    notice_prefix: &str,
    candidates: impl IntoIterator<Item = (&'static str, Value)>,
) -> Vec<(&'static str, Value)> {
    if entries.iter().any(|e| e.entry_id == own_reply) {
        return Vec::new();
    }
    let persisted: Vec<&Value> = entries
        .iter()
        .filter(|e| e.entry_id.starts_with(notice_prefix))
        .filter_map(|e| e.custom.as_ref().map(|c| &c.data))
        .collect();
    candidates
        .into_iter()
        .filter(|(kind, message)| !persisted.contains(&&notice_data(kind, message)))
        .collect()
}

/// Move `order.moved` right after `order.after`. A no-op when the anchor is
/// not in `list`; moved ids not in `list`, and the anchor itself (the log is
/// caller-writable), are skipped.
fn apply_order(list: &mut Vec<(String, AgentMessage)>, order: &MessageOrder) {
    if !list.iter().any(|(id, _)| *id == order.after) {
        return;
    }
    let mut moved: Vec<(String, AgentMessage)> = Vec::new();
    for id in order.moved.iter().filter(|id| **id != order.after) {
        if let Some(pos) = list.iter().position(|(lid, _)| lid == id) {
            moved.push(list.remove(pos));
        }
    }
    let at = list
        .iter()
        .position(|(id, _)| *id == order.after)
        .map_or(list.len(), |anchor| anchor + 1);
    list.splice(at..at, moved);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clients::session::LoadedCustom;
    use crate::types::event::StopReason;
    use crate::types::message::empty_assistant;

    /// A window with no compaction before it.
    fn build(
        session_id: &str,
        entries: &[LoadedEntry],
        start: usize,
        prev_watermark: Option<&str>,
        own_reply: Option<&str>,
    ) -> Window {
        let known = FileNames::default();
        super::build(
            session_id,
            entries,
            start,
            &known,
            prev_watermark,
            own_reply,
        )
    }

    fn msg(id: &str, message: AgentMessage) -> LoadedEntry {
        LoadedEntry {
            entry_id: id.into(),
            message: Some(message),
            custom: None,
            origin: None,
        }
    }

    fn custom(id: &str, custom_type: &str, data: Value) -> LoadedEntry {
        LoadedEntry {
            entry_id: id.into(),
            message: None,
            custom: Some(LoadedCustom {
                custom_type: custom_type.into(),
                data,
            }),
            origin: None,
        }
    }

    fn user(text: &str) -> AgentMessage {
        AgentMessage::user_text(text)
    }

    fn reply(text: &str) -> AgentMessage {
        let mut a = empty_assistant("p", "m");
        a.content = vec![ContentBlock::text(text)];
        AgentMessage::Assistant(a)
    }

    fn ids(window: &Window) -> Vec<&str> {
        window.candidate.iter().map(|(id, _)| id.as_str()).collect()
    }

    /// chat-ux W1.3: the `command` row a `/compact` leaves, and the
    /// compaction's notices, never reach the model.
    #[test]
    fn command_row_is_not_sent_to_the_model() {
        let entries = [
            msg("u1", user("Add per-hook retry policies.")),
            msg("a1", reply("Done.")),
            custom(
                "e_idem_msg-1",
                crate::compaction::COMMAND_ROW,
                crate::compaction::command_data(
                    "/compact keep the retry decisions",
                    Some("keep the retry decisions"),
                    "cmp_1",
                    1,
                ),
            ),
            custom(
                "e_cmp_1_started",
                "notice",
                json!({ "reason": "compacting", "message": "compacting the conversation…" }),
            ),
            msg("u2", user("Now the queue.")),
        ];
        let w = build("s_test", &entries, 0, None, None);
        assert_eq!(ids(&w), ["u1", "a1", "u2"]);
        let text = serde_json::to_string(&w.candidate).unwrap();
        assert!(!text.contains("/compact"), "{text}");
    }

    #[test]
    fn historical_blank_replies_are_skipped_and_function_only_replies_are_replayed() {
        let mut assistant = empty_assistant("p", "m");
        let empty = AgentMessage::Assistant(assistant.clone());
        assistant.content.push(
            serde_json::from_value(json!({
                "type": "function_call", "id": "c1", "function_id": "f", "arguments": {}
            }))
            .unwrap(),
        );
        let entries = [
            msg("question", user("go")),
            msg("empty", empty),
            msg("call", AgentMessage::Assistant(assistant)),
            msg("result", result("done")),
            msg("whitespace", reply(" \n\t")),
            msg("followup", user("continue")),
        ];
        assert_eq!(
            ids(&build("s_test", &entries, 0, None, None)),
            ["question", "call", "result", "followup"]
        );
    }

    /// A reply cut at the output limit before any call or text is not sent
    /// again (adapters that keep it send a bare assistant row); a cut reply
    /// with text, and reasoning that ended on its own, still are.
    #[test]
    fn a_reply_cut_before_any_call_or_text_is_not_resent() {
        let answer = |stop_reason: StopReason, content: Vec<ContentBlock>| {
            let mut a = empty_assistant("p", "m");
            a.stop_reason = stop_reason;
            a.content = content;
            AgentMessage::Assistant(a)
        };
        let thought = || ContentBlock::Thinking {
            text: "planning".into(),
            signature: None,
        };
        let entries = [
            msg("question", user("go")),
            msg("cut", answer(StopReason::Length, vec![thought()])),
            msg(
                "cut_text",
                answer(
                    StopReason::Length,
                    vec![thought(), ContentBlock::text("Half")],
                ),
            ),
            msg("thought", answer(StopReason::End, vec![thought()])),
            msg("followup", user("continue")),
        ];
        assert_eq!(
            ids(&build("s_test", &entries, 0, None, None)),
            ["question", "cut_text", "thought", "followup"]
        );
    }

    #[test]
    fn file_blocks_reach_the_window_as_attachment_blocks_for_the_session() {
        let with_file: AgentMessage = serde_json::from_value(json!({
            "role": "user", "timestamp": 1, "content": [
                { "type": "text", "text": "What is in @attachment(id=\"a_1\")?" },
                { "type": "file", "attachment_id": "a_1", "name": "notes.md", "mime": "text/markdown", "size": 42 }
            ]
        }))
        .unwrap();
        let entries = vec![msg("u1", with_file.clone())];
        let w = build("s_42", &entries, 0, None, None);
        match &w.candidate[0].1 {
            AgentMessage::User(u) => assert_eq!(
                u.content,
                vec![
                    ContentBlock::text("What is in notes.md?"),
                    ContentBlock::text(
                        "<attachment id=\"a_1\" name=\"notes.md\" mime=\"text/markdown\" size=\"42\">\nRead it with session::read-attachment {\"session_id\":\"s_42\",\"attachment_id\":\"a_1\"}\n</attachment>"
                    ),
                ]
            ),
            other => panic!("{other:?}"),
        }
        // The persisted entry keeps its file block.
        assert_eq!(entries[0].message.as_ref(), Some(&with_file));
    }

    /// Prevents: a compaction changing the messages it keeps, which costs the
    /// cached prefix after the summary and the reasoning bound to it.
    #[test]
    fn the_messages_a_compaction_keeps_read_as_they_were_sent() {
        let sent = |text: &str, files: &[(&str, &str)]| -> AgentMessage {
            let mut content = vec![json!({ "type": "text", "text": text })];
            content.extend(files.iter().map(|(id, name)| {
                json!({ "type": "file", "attachment_id": id, "name": name, "mime": "image/png", "size": 1 })
            }));
            serde_json::from_value(json!({ "role": "user", "timestamp": 1, "content": content }))
                .unwrap()
        };
        let both = r#"fix @attachment(id="a_2") as in @attachment(id="a_1")"#;
        let result: AgentMessage = serde_json::from_value(json!({
            "role": "function_result", "function_call_id": "c1", "function_id": "f",
            "content": [{ "type": "file", "attachment_id": "a_4", "name": "plan.md", "mime": "text/markdown", "size": 1 }],
            "details": null, "is_error": false, "timestamp": 1
        }))
        .unwrap();
        let notice = sent(both, &[("a_6", "rules.md")]);
        let order = MessageOrder {
            after: "r1".into(),
            moved: vec!["u3".into(), "u4".into()],
        };
        let long = "n".repeat(9_000);
        let entries = vec![
            msg("u1", sent("one", &[("a_1", "image.png")])),
            msg("a1", reply("ok")),
            msg("u2", sent(both, &[("a_2", "image.png")])),
            custom("n1", MODEL_NOTICE, notice_data("hook", &json!(notice))),
            // Both arrived while a2 generated: the model has them after its result.
            msg(
                "u3",
                sent(
                    r#"@attachment(id="a_3") @attachment(id="a_4")"#,
                    &[("a_3", "plan.md")],
                ),
            ),
            msg(
                "u4",
                sent(r#"by @attachment(id="a_6")"#, &[("a_5", "Rules.md")]),
            ),
            msg("a2", call("c1")),
            msg("r1", result),
            custom("o1", MESSAGE_ORDER, order.to_data()),
            msg("a3", reply("ok")),
            // Past what is remembered: the first names go.
            msg("u5", sent("long", &[("b_1", &long), ("b_2", &long)])),
            msg("a4", reply("ok")),
            msg("u6", sent(both, &[])),
        ];
        let known = FileNames::default();
        let whole = build("s", &entries, 0, None, None).candidate;
        assert_eq!(
            whole.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
            [
                "u1", "a1", "u2", "n1", "a2", "r1", "u3", "u4", "a3", "u5", "a4", "u6"
            ]
        );
        let words = |at: usize| ContentBlock::join_text(&whole[at].1.content()[..1]);
        assert_eq!(
            words(2),
            r#"fix image.png (a_2) as in image.png (@attachment(id="a_1"))"#
        );
        assert_eq!(whole[3].1, notice, "a notice stays as it was sent");
        assert_eq!(words(6), r#"plan.md (a_3) plan.md (@attachment(id="a_4"))"#);
        assert_eq!(words(7), r#"by rules.md (@attachment(id="a_6"))"#);
        assert_eq!(words(11), both, "forgotten");

        // The window that opens at message `tail`, after a compaction of the
        // one that opened at `from` with `files`.
        let compact = |from: usize, files: &FileNames, tail: usize| {
            let id = whole[tail].0.as_str();
            let mut data = json!({ "summary": "s", "tail_start_entry_id": id });
            let before = files_before(Some(id), &entries, &whole[from..], files);
            crate::compaction::record_files(&mut data, &before);
            let mut log = entries.clone();
            log.push(custom("k", "compaction", data));
            let anchor = crate::turn_loop::compaction_anchor("s", &log);
            let window =
                super::build("s", &log, anchor.window_start, &anchor.files, None, None).candidate;
            assert_eq!(window, whole[tail..], "from {id}, after one from {from}");
            anchor.files
        };
        let mut files = known.clone();
        for tail in 1..whole.len() {
            compact(0, &known, tail);
            files = compact(tail - 1, &files, tail);
        }
        // All summarised: the next message still finds a file by its name.
        let all = files_before(None, &entries, &whole[whole.len() - 1..], &files);
        assert_eq!(all, files_before(None, &entries, &whole, &known));
    }

    /// Prevents: a compaction that takes what the harness tells the model for
    /// the start of the last exchange, and summarises the question.
    #[test]
    fn only_what_someone_sent_opens_an_exchange() {
        let from = |id: &str, origin: Value| {
            let mut entry = msg(id, user("said"));
            entry.origin = Some(origin);
            entry
        };
        let notice = json!(user("[harness] registry changed"));
        let entries = [
            msg("person", user("go")),
            custom(
                "notice",
                MODEL_NOTICE,
                notice_data("registry-changed", &notice),
            ),
            msg("reply", reply("ok")),
            from("skills", json!({ "skill_update": true })),
            from("rejected", json!({ "turn_id": "t", "validation": true })),
            from("cut", json!({ "turn_id": "t", "resume": true })),
            from("report", json!({ "notification": true, "binding": "b" })),
            from("task", json!({ "spawn": true })),
            // Typed in the terminal of an agent that the conversation had.
            from("typed", json!({ "turn_id": "t" })),
        ];
        let window = build("s", &entries, 0, None, None);
        let nobodys: Vec<&str> = notice_indices(&entries, &window.candidate)
            .into_iter()
            .map(|index| window.candidate[index].0.as_str())
            .collect();
        assert_eq!(nobodys, ["notice", "skills", "rejected", "cut"]);
        // The indices are the slice's.
        assert_eq!(notice_indices(&entries, &window.candidate[3..5]), [0, 1]);
    }

    /// Prevents: a name that is known or not with how much of the log a step
    /// read (crate::context_path), or with what came after the message.
    #[test]
    fn a_name_comes_only_from_the_window_and_the_messages_before() {
        let sent = |text: &str, id: &str, name: &str| -> AgentMessage {
            serde_json::from_value(json!({
                "role": "user", "timestamp": 1, "content": [
                    { "type": "text", "text": text },
                    { "type": "file", "attachment_id": id, "name": name, "mime": "text/markdown", "size": 1 }
                ]
            }))
            .unwrap()
        };
        let entries = vec![
            msg("u1", sent("one", "a_1", "one.md")),
            msg("a1", reply("ok")),
            msg("u2", sent("two", "a_2", "two.md")),
            msg("a2", reply("ok")),
            msg(
                "u3",
                user(
                    "@attachment(id=\"a_1\"), @attachment(id=\"a_2\") or @attachment(id=\"a_3\")?",
                ),
            ),
            msg("a3", reply("ok")),
            msg("u4", sent("three", "a_3", "three.md")),
        ];
        let read = |entries: &[LoadedEntry], start: usize| {
            let window = build("s", entries, start, None, None).candidate;
            let (_, message) = window.into_iter().find(|(id, _)| id == "u3").unwrap();
            ContentBlock::join_text(message.content())
        };
        let whole = "one.md (@attachment(id=\"a_1\")), two.md (@attachment(id=\"a_2\")) or @attachment(id=\"a_3\")?";
        assert_eq!(read(&entries, 0), whole);
        assert_eq!(read(&entries[..5], 0), whole);
        // From u2, after a record that keeps no names.
        let from_u2 =
            "@attachment(id=\"a_1\"), two.md (@attachment(id=\"a_2\")) or @attachment(id=\"a_3\")?";
        assert_eq!(read(&entries, 2), from_u2);
        assert_eq!(read(&entries[2..], 0), from_u2);
    }

    #[test]
    fn a_persisted_notice_replays_where_it_was_sent() {
        let notice = json!({"role": "user", "content": [{"type": "text", "text": "[harness] registry changed"}], "timestamp": 1});
        let entries = vec![
            msg("u1", user("hi")),
            custom("n1", MODEL_NOTICE, notice_data("registry-changed", &notice)),
            msg("a1", reply("done")),
        ];
        let w = build("s_test", &entries, 0, None, None);
        assert_eq!(ids(&w), ["u1", "n1", "a1"]);
        match &w.candidate[1].1 {
            AgentMessage::User(u) => assert_eq!(
                u.content,
                vec![ContentBlock::text("[harness] registry changed")]
            ),
            other => panic!("{other:?}"),
        }
        assert!(w.new_order.is_none());
        assert_eq!(
            latest_notice_text(&entries, &w, "registry-changed"),
            Some("[harness] registry changed")
        );
        // Summarized away (the window opens after it): no longer told.
        let compacted = build("s_test", &entries, 2, None, None);
        assert_eq!(
            latest_notice_text(&entries, &compacted, "registry-changed"),
            None
        );
    }

    #[test]
    fn a_mid_generation_user_moves_after_the_reply_and_stays_there() {
        // u2 arrived while a1 generated (after watermark u1), so it sits
        // before a1 in the log.
        let entries = vec![
            msg("u1", user("go")),
            msg("u2", user("steer")),
            msg("a1", reply("ok")),
        ];
        let first = build("s_test", &entries, 0, Some("u1"), None);
        assert_eq!(ids(&first), ["u1", "a1", "u2"]);
        let order = first.new_order.clone().expect("a move is decided");
        assert_eq!(
            order,
            MessageOrder {
                after: "a1".into(),
                moved: vec!["u2".into()]
            }
        );

        // Later steps: the move is in the log; the watermark has advanced.
        let mut later = entries.clone();
        later.push(custom("o1", MESSAGE_ORDER, order.to_data()));
        later.push(msg("a2", reply("answer")));
        let next = build("s_test", &later, 0, Some("a1"), None);
        assert_eq!(ids(&next), ["u1", "a1", "u2", "a2"]);
        assert!(next.new_order.is_none());
    }

    #[test]
    fn harness_notices_never_move_and_the_opening_message_stays_first() {
        let notice =
            json!({"role": "user", "content": [{"type": "text", "text": "hint"}], "timestamp": 1});
        let entries = vec![
            msg("u1", user("go")),
            custom("n1", MODEL_NOTICE, notice_data("hook", &notice)),
            msg("a1", reply("ok")),
        ];
        // The notice was logged after the watermark but was sent before a1.
        let w = build("s_test", &entries, 0, Some("u1"), None);
        assert_eq!(ids(&w), ["u1", "n1", "a1"]);
        assert!(w.new_order.is_none());
    }

    #[test]
    fn the_compaction_tail_is_cut_in_the_order_the_model_saw() {
        let order = MessageOrder {
            after: "a1".into(),
            moved: vec!["u2".into()],
        };
        let entries = vec![
            msg("u1", user("go")),
            msg("u2", user("steer")),
            msg("a1", reply("ok")),
            custom("o1", MESSAGE_ORDER, order.to_data()),
            msg("a2", reply("answer")),
        ];
        // Model order is u1 a1 u2 a2. A tail from a1 keeps u2 (logged
        // before a1); a tail from u2 drops a1 (summarized before it); a
        // window opening after o1 (a null boundary) starts at a2.
        assert_eq!(
            ids(&build("s_test", &entries, 2, Some("a1"), None)),
            ["a1", "u2", "a2"]
        );
        assert_eq!(
            ids(&build("s_test", &entries, 1, Some("a1"), None)),
            ["u2", "a2"]
        );
        assert_eq!(ids(&build("s_test", &entries, 4, Some("a1"), None)), ["a2"]);
        assert!(
            build("s_test", &entries, 5, Some("a1"), None)
                .candidate
                .is_empty()
        );
    }

    fn call(tag: &str) -> AgentMessage {
        let mut a = empty_assistant("p", "m");
        a.content = vec![
            ContentBlock::text(tag),
            serde_json::from_value(
                json!({"type": "function_call", "id": "c1", "function_id": "f", "arguments": {}}),
            )
            .expect("call fixture"),
        ];
        AgentMessage::Assistant(a)
    }

    fn result(tag: &str) -> AgentMessage {
        serde_json::from_value(json!({
            "role": "function_result", "function_call_id": "c1", "function_id": "f",
            "content": [{"type": "text", "text": tag}], "details": null, "is_error": false, "timestamp": 0
        }))
        .expect("result fixture")
    }

    fn fn_call(id: &str, function_id: &str, arguments: Value) -> AgentMessage {
        let mut a = empty_assistant("p", "m");
        a.content = vec![
            serde_json::from_value(json!({"type": "function_call", "id": id,
                "function_id": function_id, "arguments": arguments}))
            .expect("call fixture"),
        ];
        AgentMessage::Assistant(a)
    }

    fn fn_result(id: &str, function_id: &str, is_error: bool) -> AgentMessage {
        serde_json::from_value(json!({
            "role": "function_result", "function_call_id": id, "function_id": function_id,
            "content": [{"type": "text", "text": "ok"}], "details": null, "is_error": is_error,
            "timestamp": 0
        }))
        .expect("result fixture")
    }

    #[test]
    fn a_successful_call_is_held_only_with_its_call_in_the_window() {
        const TODO: &str = "harness::todo";
        let log = |call: AgentMessage, result: AgentMessage| {
            vec![msg("u1", user("u1")), msg("a1", call), msg("r1", result)]
        };
        let todo_call = || fn_call("c1", TODO, json!({"items": []}));
        let ok = log(todo_call(), fn_result("c1", TODO, false));
        assert!(holds_successful_call(&build("s", &ok, 0, None, None), TODO));
        assert!(log_holds_successful_result(&ok, TODO));

        let failed = log(todo_call(), fn_result("c1", TODO, true));
        assert!(!holds_successful_call(
            &build("s", &failed, 0, None, None),
            TODO
        ));
        assert!(!log_holds_successful_result(&failed, TODO));

        let other = log(todo_call(), fn_result("c1", "f", false));
        assert!(!holds_successful_call(
            &build("s", &other, 0, None, None),
            TODO
        ));

        // The call was cut away: the result alone does not show the list.
        assert!(!holds_successful_call(
            &build("s", &ok, 2, None, None),
            TODO
        ));

        // agent-call mode: the block names the wrapper, the result the tool.
        let wrapped = log(
            fn_call("c1", "agent_call", json!({"function": TODO, "payload": {}})),
            fn_result("c1", TODO, false),
        );
        assert!(holds_successful_call(
            &build("s", &wrapped, 0, None, None),
            TODO
        ));
    }

    /// The live prefill-400 repro: a notification logged while a2 generated
    /// sits before it; the re-generate must end with the notification.
    #[test]
    fn a_notification_logged_mid_generation_ends_the_window() {
        let entries = vec![
            msg("u", user("task")),
            msg("a1", reply("a1")),
            msg("n", user("notif")),
            msg("a2", reply("a2")),
        ];
        assert_eq!(
            ids(&build("s_test", &entries, 0, Some("a1"), None)),
            ["u", "a1", "a2", "n"]
        );
    }

    #[test]
    fn calls_results_and_trailing_users_stay_in_place() {
        // Pending calls: results follow, so the wire never ends on the reply.
        let pending = vec![
            msg("u", user("task")),
            msg("n", user("notif")),
            msg("a1", call("a1")),
        ];
        let w = build("s_test", &pending, 0, Some("u"), None);
        assert_eq!(ids(&w), ["u", "n", "a1"]);
        assert!(w.new_order.is_none());
        // A call answered after the arrival: it moves after the result.
        let answered = vec![
            msg("u", user("task")),
            msg("n", user("notif")),
            msg("a1", call("a1")),
            msg("r1", result("r1")),
        ];
        assert_eq!(
            ids(&build("s_test", &answered, 0, Some("u"), None)),
            ["u", "a1", "r1", "n"]
        );
        // Only the user message moves; the call/result pairing stays intact.
        let paired = vec![
            msg("u", user("task")),
            msg("a1", call("a1")),
            msg("r1", result("r1")),
            msg("n", user("notif")),
            msg("a2", reply("a2")),
        ];
        assert_eq!(
            ids(&build("s_test", &paired, 0, Some("a1"), None)),
            ["u", "a1", "r1", "a2", "n"]
        );
        // Already ending on the user: nothing to do.
        let steer = vec![
            msg("u", user("task")),
            msg("a1", reply("a1")),
            msg("s", user("steer")),
        ];
        assert!(
            build("s_test", &steer, 0, Some("u"), None)
                .new_order
                .is_none()
        );
    }

    /// A redelivered step whose first attempt left its reply entry (a2)
    /// empty: this generation overwrites a2, so the window never shows it and
    /// the notification logged before it trails without a move. Once a2
    /// holds a call and its result, the next window extends that one.
    #[test]
    fn a_redelivered_step_never_shows_its_own_stale_reply() {
        let mut empty = empty_assistant("p", "m");
        empty.content.clear();
        let mut entries = vec![
            msg("u", user("task")),
            msg("a1", reply("a1")),
            msg("n", user("notif")),
            msg("a2", AgentMessage::Assistant(empty)),
        ];
        // Redelivered with the old watermark: n counts as arrived.
        let redelivered = build("s_test", &entries, 0, Some("u"), Some("a2"));
        assert_eq!(ids(&redelivered), ["u", "a1", "n"]);
        assert!(redelivered.new_order.is_none());

        entries[3] = msg("a2", call("a2"));
        entries.push(msg("r2", result("r2")));
        let next = build("s_test", &entries, 0, Some("a2"), Some("a3"));
        assert_eq!(ids(&next), ["u", "a1", "n", "a2", "r2"]);
        assert!(next.new_order.is_none());
        assert_eq!(
            next.candidate[..redelivered.candidate.len()],
            redelivered.candidate[..]
        );

        // A dead attempt whose calls already ran keeps its reply (hiding it
        // would orphan r2 and re-issue the side effect); n, logged while it
        // generated, moves after it and its result.
        assert_eq!(
            ids(&build("s_test", &entries, 0, Some("u"), Some("a2"))),
            ["u", "a1", "a2", "r2", "n"]
        );
    }

    /// A result for an earlier reply that reused the call id is not this
    /// step's dispatch: the stale reply stays hidden.
    #[test]
    fn an_earlier_result_with_the_same_call_id_is_not_a_dispatch() {
        let entries = vec![
            msg("u", user("task")),
            msg("a1", call("a1")),
            msg("r1", result("r1")),
            msg("a2", call("a2")),
        ];
        assert_eq!(
            ids(&build("s_test", &entries, 0, Some("r1"), Some("a2"))),
            ["u", "a1", "r1"]
        );
    }

    #[test]
    fn a_session_starts_until_the_model_is_asked_or_the_hook_has_spoken() {
        let mut entries = vec![msg("u", user("task"))];
        let hook = json!({"role": "user", "content": [{"type": "text", "text": "A"}]});
        entries.push(custom("n", MODEL_NOTICE, notice_data("hook", &hook)));
        assert!(session_starts(&entries), "another notice is no start");
        let mut told = entries.clone();
        let start = notice_data(SESSION_START_NOTICE_KIND, &hook);
        told.push(custom("s", MODEL_NOTICE, start));
        assert!(!session_starts(&told));
        entries.push(msg("a", reply("")));
        assert!(!session_starts(&entries));
    }

    #[test]
    fn what_the_start_hooks_say_is_one_text_the_model_can_take() {
        let say = |text: &str| json!({"role": "user", "content": [{"type": "text", "text": text}]});
        let call = json!({"role": "user", "content": [
            {"type": "function_call", "id": "c", "function_id": "a::b", "arguments": {}}]});
        let nothing = [
            say(" \n"),
            call,
            json!({"role": "user", "content": []}),
            json!(1),
        ];
        assert_eq!(session_start_text(&nothing), None);
        assert_eq!(session_start_text(&[]), None);

        let mut messages = nothing.to_vec();
        messages.extend([say("A"), say("B")]);
        let text = session_start_text(&messages).unwrap();
        let (source, said) = text.split_once('\n').unwrap();
        assert!(source.contains("not from the person"), "{source}");
        assert_eq!(said, "A\n\nB");

        let long = session_start_text(&[say(&"é".repeat(SESSION_START_CHARS + 1))]).unwrap();
        assert_eq!(long.matches('é').count(), SESSION_START_CHARS);
        assert!(long.ends_with("(truncated)"), "the model sees the cut");
    }

    #[test]
    fn a_retried_step_sends_only_the_notices_it_has_not_persisted() {
        let a = json!({"role": "user", "content": [{"type": "text", "text": "A"}], "timestamp": 1});
        let b = json!({"role": "user", "content": [{"type": "text", "text": "B"}], "timestamp": 1});
        let mut entries = vec![
            msg("u", user("task")),
            custom("e_t_0_notice_0", MODEL_NOTICE, notice_data("hook", &a)),
        ];
        let fresh = unsent_notices(
            &entries,
            "e_t_0_assistant",
            "e_t_0_notice_",
            [("hook", a.clone()), ("hook", b.clone())],
        );
        assert_eq!(fresh, [("hook", b.clone())]);
        // Once the reply entry exists the request went out: nothing more.
        entries.push(msg("e_t_0_assistant", reply("")));
        assert!(
            unsent_notices(&entries, "e_t_0_assistant", "e_t_0_notice_", [("hook", b)]).is_empty()
        );
    }

    /// The log is caller-writable: an order that lists its own anchor keeps
    /// the anchor in place and still moves the rest.
    #[test]
    fn an_order_listing_its_own_anchor_moves_only_the_rest() {
        let entries = vec![
            msg("u1", user("go")),
            msg("u2", user("steer")),
            msg("a1", reply("ok")),
            custom(
                "o1",
                MESSAGE_ORDER,
                json!({"after": "a1", "moved": ["a1", "u2"]}),
            ),
            custom("o2", MESSAGE_ORDER, json!({"after": "u1", "moved": ["u1"]})),
        ];
        assert_eq!(
            ids(&build("s_test", &entries, 0, None, None)),
            ["u1", "a1", "u2"]
        );
    }

    #[test]
    fn thinking_logged_before_a_compaction_record_is_stripped_and_later_thinking_kept() {
        let thought = |text: &str| {
            let mut a = empty_assistant("p", "m");
            a.content = vec![
                ContentBlock::Thinking {
                    text: String::new(),
                    signature: Some("sig".into()),
                },
                ContentBlock::RedactedThinking { data: "x".into() },
                ContentBlock::text(text),
            ];
            AgentMessage::Assistant(a)
        };
        let entries = vec![
            msg("u1", user("hi")),
            msg("a1", thought("kept tail")),
            custom(
                "c1",
                "compaction",
                json!({"summary": "s", "tail_start_entry_id": "u1"}),
            ),
            msg("a2", thought("after the summary")),
        ];
        let mut w = build("s_test", &entries, 0, None, None);
        strip_thinking_logged_before(&mut w, &entries[..2]);
        let blocks = |i: usize| match &w.candidate[i].1 {
            AgentMessage::Assistant(a) => a.content.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(blocks(1), vec![ContentBlock::text("kept tail")]);
        assert_eq!(blocks(2).len(), 3, "thinking signed after the record stays");
    }

    #[test]
    fn binding_models_are_matched_by_id_and_dated_or_prefixed_forms() {
        assert!(binds_thinking("claude-opus-5-5"));
        assert!(binds_thinking("claude-opus-5-5-20260901"));
        assert!(binds_thinking("anthropic.claude-fable-5-1"));
        assert!(binds_thinking("claude-code/claude-opus-5-5"));
        assert!(binds_thinking("claude-sonnet-5-5"));
        assert!(binds_thinking("anthropic.claude-sonnet-5-5"));
        assert!(binds_thinking("claude-haiku-5-5"));
        assert!(!binds_thinking("claude-haiku-4-5"));
        assert!(!binds_thinking("claude-mythos-5-1"));
        assert!(!binds_thinking("claude-opus-5"));
        assert!(!binds_thinking("claude-sonnet-5"));
    }

    #[test]
    fn codex_models_strip_compacted_thinking_but_keep_pruning() {
        assert!(strips_thinking_at_compaction("codex/gpt-6.2-sol"));
        assert!(strips_thinking_at_compaction(
            "openai-codex::codex/gpt-6.2-sol"
        ));
        assert!(!binds_thinking("codex/gpt-6.2-sol"));
        assert!(strips_thinking_at_compaction("claude-opus-5-5"));
        assert!(!strips_thinking_at_compaction("gpt-6.2-sol"));
        assert!(!strips_thinking_at_compaction("claude-mythos-5-1"));
    }

    #[test]
    fn a_non_user_hook_append_is_sent_as_it_replays() {
        let assistant =
            json!({"role": "assistant", "content": [{"type": "text", "text": "recall"}]});
        let sent = replayed(&assistant).expect("its text replays as a user message");
        assert_eq!(sent["role"], "user");
        let entries = vec![
            msg("u1", user("go")),
            custom("n1", MODEL_NOTICE, notice_data("hook", &sent)),
        ];
        let replay =
            serde_json::to_value(&build("s_test", &entries, 0, None, None).candidate[1].1).unwrap();
        assert_eq!(replay, sent);
        // No text to show: never sent, rather than sent as an empty block.
        assert!(replayed(&json!({"role": "assistant", "content": []})).is_none());
    }
}
