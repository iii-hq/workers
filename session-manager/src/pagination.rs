//! Block segmentation and elision behind the lazy transcript readers,
//! `session::messages-tail` and `session::messages-range`.
//!
//! WHY a separate reader rather than options on `session::messages`: a UI
//! opening a long session wants the newest few exchanges and nothing else,
//! and wants a run of 300 function calls to arrive as "300 calls, here is the
//! last one" until someone asks to see them all. Both are read-time shapings
//! of the same stored entries. Nothing here touches what is on disk, and
//! `session::messages` keeps returning every entry in full.
//!
//! The unit of pagination is the *block*: one entry, or one *activity run*
//! (a maximal stretch of assistant messages that call functions, the
//! results answering them, and the observer notification entries that led
//! the agent to them). A page never cuts inside a block, so a reader can never
//! receive a call without room for its result, or the tail half of a run
//! whose head it would have collapsed together with. Runs mirror what the
//! console collapses behind "show all", deliberately a little coarser: a
//! coarser unit can only make page boundaries safer.

use serde_json::Value;

use crate::types::{AgentMessage, ContentBlock, JsonMap, RawJson, SessionEntry};

/// One pagination unit: a half-open index range into the path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub start: usize,
    pub end: usize,
    pub kind: BlockKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    /// A plain entry: user prompt, terminal assistant prose, bookkeeping.
    Single,
    /// Function calls, their results and the observer notifications that led
    /// to them.
    ActivityRun,
}

impl Block {
    pub fn contains(&self, idx: usize) -> bool {
        idx >= self.start && idx < self.end
    }
}

/// Split `path` (oldest first) into blocks.
pub fn activity_blocks(path: &[&SessionEntry]) -> Vec<Block> {
    let members: Vec<bool> = path.iter().map(|entry| is_run_member(entry)).collect();
    blocks_of(&members)
}

/// [`activity_blocks`] from each path entry's [`is_run_member`] flag.
pub fn blocks_of(members: &[bool]) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut run_start: Option<usize> = None;
    for (idx, &member) in members.iter().enumerate() {
        if member {
            run_start.get_or_insert(idx);
            continue;
        }
        if let Some(start) = run_start.take() {
            blocks.push(Block {
                start,
                end: idx,
                kind: BlockKind::ActivityRun,
            });
        }
        blocks.push(Block {
            start: idx,
            end: idx + 1,
            kind: BlockKind::Single,
        });
    }
    if let Some(start) = run_start {
        blocks.push(Block {
            start,
            end: members.len(),
            kind: BlockKind::ActivityRun,
        });
    }
    blocks
}

/// Index of the block containing the entry at path index `idx`, if any.
pub fn block_index_of(blocks: &[Block], idx: usize) -> Option<usize> {
    blocks.iter().position(|b| b.contains(idx))
}

/// The harness's observer notification bookkeeping. Newer writers mark it in
/// `origin`; the id prefixes cover transcripts written before they did.
/// Both halves of a notification (the user-role message and the custom record)
/// belong with the calls they caused, never on the far side of a page cut.
const NOTIFICATION_ID_PREFIXES: &[&str] = &[
    "e_fire_",
    "e_notify_",
    "e_expire_",
    "e_stalespawn_",
    "e_claimfail_",
    "e_condfail_",
    "e_trigfired_",
    "e_trigexpired_",
    "e_trigstale_",
];
/// The custom type (and `origin` flag) of a notification record: `observer_fired`,
/// and `trigger_fired` in transcripts the 0.25 harness wrote.
const NOTIFICATION_CUSTOM_TYPES: &[&str] = &["observer_fired", "trigger_fired"];

fn is_notification_custom_type(custom_type: &str) -> bool {
    NOTIFICATION_CUSTOM_TYPES.contains(&custom_type)
}

fn origin_flag(origin: Option<&JsonMap>, key: &str) -> bool {
    origin
        .and_then(|o| o.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn is_notification_entry(id: &str, origin: Option<&JsonMap>) -> bool {
    origin_flag(origin, "notification")
        || NOTIFICATION_CUSTOM_TYPES
            .iter()
            .any(|flag| origin_flag(origin, flag))
        || NOTIFICATION_ID_PREFIXES.iter().any(|p| id.starts_with(p))
}

fn has_function_call(content: &[ContentBlock]) -> bool {
    content
        .iter()
        .any(|b| matches!(b, ContentBlock::FunctionCall { .. }))
}

/// Whether `entry` belongs in an activity run: an assistant message that
/// calls functions, a function result, or an observer notification entry.
pub fn is_run_member(entry: &SessionEntry) -> bool {
    match entry {
        SessionEntry::Message {
            id,
            origin,
            message,
            ..
        } => match &**message {
            AgentMessage::Assistant { content, .. } => has_function_call(content),
            AgentMessage::FunctionResult { .. } => true,
            AgentMessage::User { .. } => is_notification_entry(id, origin.as_ref()),
            AgentMessage::Custom { custom_type, .. } => {
                is_notification_custom_type(custom_type)
                    || is_notification_entry(id, origin.as_ref())
            }
        },
        SessionEntry::Custom {
            id,
            origin,
            custom_type,
            ..
        } => is_notification_custom_type(custom_type) || is_notification_entry(id, origin.as_ref()),
    }
}

/// An entry only the person sees: the harness's card about a message that waits
/// for their answer, read from here however much the agent does after it.
fn is_person_only(entry: &SessionEntry) -> bool {
    let (SessionEntry::Message { origin, .. } | SessionEntry::Custom { origin, .. }) = entry;
    origin_flag(origin.as_ref(), "person_only")
}

/// Which entries of a run the collapsed view still needs whole: the last
/// assistant message that calls functions (the console shows its last call
/// while collapsed), the results answering that message's calls, the
/// notification entries (tiny, and drawn as the phase's header), and what only
/// the person sees. Returns one flag per entry of `run`, `true` = keep whole.
pub fn kept_in_collapsed_run(run: &[&SessionEntry]) -> Vec<bool> {
    let last_call_idx = run.iter().rposition(|e| {
        !is_person_only(e) && matches!(
            e,
            SessionEntry::Message { message, .. }
                if matches!(&**message, AgentMessage::Assistant { content, .. } if has_function_call(content))
        )
    });
    let last_call_ids: Vec<&str> = match last_call_idx.map(|i| run[i]) {
        Some(SessionEntry::Message { message, .. }) => message
            .content()
            .iter()
            .filter_map(|b| match b {
                ContentBlock::FunctionCall { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    run.iter()
        .enumerate()
        .map(|(idx, entry)| {
            if Some(idx) == last_call_idx || is_person_only(entry) {
                return true;
            }
            match entry {
                SessionEntry::Message { message, .. } => match &**message {
                    AgentMessage::FunctionResult {
                        function_call_id, ..
                    } => last_call_ids.contains(&function_call_id.as_str()),
                    AgentMessage::Assistant { .. } => false,
                    // Anything else inside a run is a notification entry.
                    _ => true,
                },
                SessionEntry::Custom { .. } => true,
            }
        })
        .collect()
}

/// The harness's single-tool wrapper: `agent_call`, and `agent_trigger` in
/// transcripts the 0.25 harness wrote. Its row label is not the function id
/// but `arguments.function` (the target) and `arguments.description` (the
/// user-facing action label), so elision keeps those two.
const AGENT_CALL_WRAPPERS: &[&str] = &["agent_call", "agent_trigger"];
/// Bound on a kept wrapper label field. The harness schema caps
/// `description` at 120 chars; a model that ignored it must not make a
/// collapsed run heavy again.
const MAX_KEPT_LABEL_CHARS: usize = 120;
/// A target id longer than this is not a real function id: drop it and let
/// the reader fall back to the wrapper's unresolved placeholder.
const MAX_KEPT_TARGET_CHARS: usize = 256;

/// Strip the heavy parts of a message the collapsed view does not draw,
/// keeping everything it needs to draw the placeholder and to swap the full
/// entry in later: text (the visible phase summaries), every `function_call`
/// id and function id (the row's identity and label), every result's
/// `function_call_id` and `is_error` (pairing and status). A wrapper
/// (`agent_call`) call also keeps its string `function` and `description`
/// arguments — its label lives there — and drops `payload`; every other
/// call's arguments become `{}`. Arguments, result bodies, details and
/// thinking are what a 300-call run is heavy with, and exactly what
/// `session::messages-range` brings back on demand.
pub fn elide_message(message: &mut AgentMessage) {
    match message {
        AgentMessage::Assistant { content, .. } => {
            content.retain(|b| !matches!(b, ContentBlock::Thinking { .. }));
            for block in content.iter_mut() {
                if let ContentBlock::FunctionCall {
                    function_id,
                    arguments,
                    ..
                } = block
                {
                    // The label copies a few fields of readable arguments,
                    // so it is no deeper than they are.
                    *arguments = AGENT_CALL_WRAPPERS
                        .contains(&function_id.as_str())
                        .then(|| arguments.to_value().ok())
                        .flatten()
                        .and_then(|value| RawJson::from_value(&agent_call_label(&value)).ok())
                        .unwrap_or_else(RawJson::empty_object);
                }
            }
        }
        AgentMessage::FunctionResult {
            content, details, ..
        } => {
            content.clear();
            *details = RawJson::null();
        }
        AgentMessage::User { .. } | AgentMessage::Custom { .. } => {}
    }
}

/// The label half of an `agent_call` wrapper's arguments: `function`
/// (when a plausible id) and `description` (bounded), both only when they
/// are strings. Everything else — `payload` above all — is dropped.
fn agent_call_label(arguments: &Value) -> Value {
    let mut kept = JsonMap::new();
    if let Some(target) = arguments
        .get("function")
        .and_then(Value::as_str)
        .filter(|target| target.chars().count() <= MAX_KEPT_TARGET_CHARS)
    {
        kept.insert("function".into(), Value::String(target.to_string()));
    }
    if let Some(description) = arguments.get("description").and_then(Value::as_str) {
        kept.insert(
            "description".into(),
            Value::String(description.chars().take(MAX_KEPT_LABEL_CHARS).collect()),
        );
    }
    Value::Object(kept)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(id: &str, message: Value) -> SessionEntry {
        serde_json::from_value(json!({
            "kind": "message", "id": id, "parent_id": null, "timestamp": 1, "message": message
        }))
        .unwrap()
    }

    fn user(id: &str) -> SessionEntry {
        entry(
            id,
            json!({ "role": "user", "content": [{ "type": "text", "text": "q" }], "timestamp": 1 }),
        )
    }

    fn prose(id: &str) -> SessionEntry {
        entry(
            id,
            json!({ "role": "assistant", "content": [{ "type": "text", "text": "done" }],
                    "stop_reason": "end", "model": "m", "provider": "p", "timestamp": 1 }),
        )
    }

    fn call(id: &str, call_id: &str, text: Option<&str>) -> SessionEntry {
        let mut content = vec![];
        if let Some(text) = text {
            content.push(json!({ "type": "text", "text": text }));
        }
        content.push(json!({ "type": "thinking", "text": "hmm" }));
        content.push(
            json!({ "type": "function_call", "id": call_id, "function_id": "shell::run",
                             "arguments": { "cmd": "ls" } }),
        );
        entry(
            id,
            json!({ "role": "assistant", "content": content, "stop_reason": "function_call",
                    "model": "m", "provider": "p", "timestamp": 1 }),
        )
    }

    fn result(id: &str, call_id: &str) -> SessionEntry {
        entry(
            id,
            json!({ "role": "function_result", "function_call_id": call_id, "function_id": "shell::run",
                    "content": [{ "type": "text", "text": "README.md" }], "details": { "code": 0 },
                    "is_error": false, "timestamp": 1 }),
        )
    }

    fn custom(id: &str, custom_type: &str) -> SessionEntry {
        serde_json::from_value(json!({
            "kind": "custom", "id": id, "parent_id": null, "timestamp": 1,
            "custom_type": custom_type, "data": {}
        }))
        .unwrap()
    }

    fn kinds(path: &[SessionEntry]) -> Vec<(usize, usize, BlockKind)> {
        let refs: Vec<&SessionEntry> = path.iter().collect();
        activity_blocks(&refs)
            .into_iter()
            .map(|b| (b.start, b.end, b.kind))
            .collect()
    }

    #[test]
    fn calls_results_and_notifications_form_one_run_between_prose() {
        let path = vec![
            user("u1"),
            call("a1", "c1", None),
            result("r1", "c1"),
            call("a2", "c2", Some("progress")),
            result("r2", "c2"),
            prose("a3"),
            user("u2"),
            // A notification pair right before the calls it caused stays with them.
            user("e_fire_sub_1_1"),
            custom("e_obsfired_sub_1_1", "observer_fired"),
            call("a4", "c4", None),
            result("r4", "c4"),
            prose("a5"),
            // A transcript the 0.25 harness wrote names the record `trigger_fired`.
            user("e_fire_sub_2_1"),
            custom("e_trigfired_sub_2_1", "trigger_fired"),
            call("a6", "c6", None),
            result("r6", "c6"),
        ];
        assert_eq!(
            kinds(&path),
            vec![
                (0, 1, BlockKind::Single),
                (1, 5, BlockKind::ActivityRun),
                (5, 6, BlockKind::Single),
                (6, 7, BlockKind::Single),
                (7, 11, BlockKind::ActivityRun),
                (11, 12, BlockKind::Single),
                (12, 16, BlockKind::ActivityRun),
            ]
        );
    }

    #[test]
    fn bookkeeping_entries_break_a_run() {
        // A compaction marker is a boundary the reader draws as its own row;
        // splitting there is always safe.
        let path = vec![
            call("a1", "c1", None),
            result("r1", "c1"),
            custom("k1", "compaction"),
            call("a2", "c2", None),
        ];
        assert_eq!(
            kinds(&path),
            vec![
                (0, 2, BlockKind::ActivityRun),
                (2, 3, BlockKind::Single),
                (3, 4, BlockKind::ActivityRun),
            ]
        );
        assert!(kinds(&[]).is_empty());
    }

    #[test]
    fn notification_flag_in_origin_counts_without_the_id_convention() {
        let mut notification = user("e_custom_id");
        if let SessionEntry::Message { origin, .. } = &mut notification {
            let mut o = JsonMap::new();
            o.insert("notification".into(), json!(true));
            *origin = Some(o);
        }
        let path = vec![notification, call("a1", "c1", None)];
        assert_eq!(kinds(&path), vec![(0, 2, BlockKind::ActivityRun)]);
    }

    #[test]
    fn collapsed_run_keeps_last_call_its_results_and_notifications() {
        let path = [
            user("e_fire_sub_1_1"),
            call("a1", "c1", Some("first")),
            result("r1", "c1"),
            call("a2", "c2", None),
            result("r2", "c2"),
            result("r2b", "c9"), // stray result for another call: elided
        ];
        let refs: Vec<&SessionEntry> = path.iter().collect();
        assert_eq!(
            kept_in_collapsed_run(&refs),
            vec![true, false, false, true, true, false]
        );
        // A run with no call entry at all (orphan results) keeps nothing but
        // notifications: every result is refetchable, nothing is the "last call".
        let orphans = [result("r1", "c1"), user("e_fire_x_1")];
        let refs: Vec<&SessionEntry> = orphans.iter().collect();
        assert_eq!(kept_in_collapsed_run(&refs), vec![false, true]);
    }

    // Prevents: a person asked about a message whose text is gone from the page,
    // because the agent went on working.
    #[test]
    fn collapsed_run_keeps_what_only_the_person_sees() {
        let person_only = |mut entry: SessionEntry| {
            if let SessionEntry::Message { origin, .. } = &mut entry {
                *origin = serde_json::from_value(json!({ "person_only": true })).unwrap();
            }
            entry
        };
        let card = [
            person_only(call("e_am_1_card", "am_1", None)),
            person_only(result("e_am_1_waits", "am_1")),
        ];
        let work = [call("a1", "c1", None), result("r1", "c1")];
        let after: Vec<&SessionEntry> = card.iter().chain(&work).collect();
        assert_eq!(kept_in_collapsed_run(&after), vec![true; 4]);
        // The agent's own last call is still the one drawn.
        let before: Vec<&SessionEntry> = work.iter().chain(&card).collect();
        assert_eq!(kept_in_collapsed_run(&before), vec![true; 4]);
    }

    #[test]
    fn elision_keeps_identity_and_text_but_drops_the_heavy_parts() {
        let SessionEntry::Message { message, .. } = call("a1", "c1", Some("summary")) else {
            unreachable!()
        };
        let mut message = *message;
        elide_message(&mut message);
        let round = serde_json::to_value(&message).unwrap();
        // Thinking gone, text kept, call keeps id + function id, arguments empty.
        assert_eq!(round["content"].as_array().unwrap().len(), 2);
        assert_eq!(round["content"][0]["text"], "summary");
        assert_eq!(round["content"][1]["id"], "c1");
        assert_eq!(round["content"][1]["function_id"], "shell::run");
        assert_eq!(round["content"][1]["arguments"], json!({}));
        assert_eq!(round["stop_reason"], "function_call");

        let SessionEntry::Message { message, .. } = result("r1", "c1") else {
            unreachable!()
        };
        let mut message = *message;
        elide_message(&mut message);
        let round = serde_json::to_value(&message).unwrap();
        assert_eq!(round["function_call_id"], "c1");
        assert_eq!(round["is_error"], false);
        assert_eq!(round["content"], json!([]));
        assert_eq!(round["details"], Value::Null);
    }

    fn wrapper_call(arguments: Value) -> AgentMessage {
        wrapper_call_named("agent_call", arguments)
    }

    fn wrapper_call_named(wrapper: &str, arguments: Value) -> AgentMessage {
        let SessionEntry::Message { message, .. } = entry(
            "a1",
            json!({ "role": "assistant", "content": [
                        { "type": "function_call", "id": "c1", "function_id": wrapper,
                          "arguments": arguments }
                    ],
                    "stop_reason": "function_call", "model": "m", "provider": "p", "timestamp": 1 }),
        ) else {
            unreachable!()
        };
        *message
    }

    fn elided_arguments(mut message: AgentMessage) -> Value {
        elide_message(&mut message);
        serde_json::to_value(&message).unwrap()["content"][0]["arguments"].clone()
    }

    /// Prevents: a reloaded transcript labeling every collapsed `agent_call`
    /// call with its bare function id while a few whole calls keep their
    /// description — the label lives inside the arguments.
    #[test]
    fn elision_keeps_the_agent_call_label_and_drops_its_payload() {
        for wrapper in AGENT_CALL_WRAPPERS {
            let message = wrapper_call_named(
                wrapper,
                json!({
                    "function": "compose::status",
                    "description": "Check existing containers",
                    "payload": { "big": "x".repeat(10_000) },
                    "_partial": true
                }),
            );
            assert_eq!(
                elided_arguments(message),
                json!({ "function": "compose::status", "description": "Check existing containers" }),
                "{wrapper}"
            );
        }
    }

    #[test]
    fn elision_bounds_or_drops_malformed_agent_call_labels() {
        let long = "d".repeat(500);
        let message = wrapper_call(json!({ "function": "fs::read", "description": long }));
        let kept = elided_arguments(message);
        assert_eq!(kept["function"], "fs::read");
        assert_eq!(kept["description"].as_str().unwrap().chars().count(), 120);

        // Non-string fields (and an implausible target) are not labels.
        let message = wrapper_call(json!({
            "function": "f".repeat(300), "description": { "nested": true }, "payload": {}
        }));
        assert_eq!(elided_arguments(message), json!({}));
        let message = wrapper_call(json!({ "function": 7, "description": ["x"] }));
        assert_eq!(elided_arguments(message), json!({}));
        // A streaming-salvaged or absent argument object stays empty.
        let message = wrapper_call(json!("{\"function\": \"x"));
        assert_eq!(elided_arguments(message), json!({}));
    }
}
