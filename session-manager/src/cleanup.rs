//! Which old tool results a clean-up may cut the output of, as pure functions
//! over a chat's entries. `session::tool-output::report` counts by these rules,
//! and the nightly pass, while it is switched on, deletes by them.
//!
//! Only a result's `content` and `details` may ever go. The call, its
//! result's place in the path and how it ended stay, and so do all messages
//! and answers. When a rule cannot tell, the result stays.
//!
//! Two rules let a result go ([`Rule`]): the chat was compacted past it, or
//! the chat is idle. What stays whatever its age is decided in two steps.
//! [`Plan`] knows the chat: the last turns, and what another branch also
//! holds. [`removable`] knows the one result: failed steps, pictures, files
//! and other bytes, and small ones. And only a function listed in
//! [`readers`] may lose output at all.
//!
//! [`cut_output`] makes the form a result has without its output. [`Waiting`]
//! is the one part that asks other workers: which chats wait for a person.

mod cut_form;
mod readers;
mod turns;
mod waiting;

pub use turns::{TurnBoundary, turn_boundaries};

pub use cut_form::{OUTPUT_REMOVED, cut_output};
pub use waiting::{Others, Waiting, question_card, settled_cards};

use std::collections::HashMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::store::EntrySummary;
use crate::types::{
    AgentMessage, ContentBlock, RawJson, Role, SessionEntry, SessionKind, SessionMeta,
    SessionStatus,
};

/// A smaller output saves less than its note and the rewrite cost.
pub const MIN_OUTPUT_BYTES: u64 = 4 * 1024;
/// Below this much of transcripts in all, a clean-up is not worth a loss.
pub const MIN_TRANSCRIPT_BYTES: u64 = 1024 * 1024 * 1024;

pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Agents still look up output from just before a compaction for a while.
const COMPACTED_MS: i64 = 2 * DAY_MS;
const IDLE_MS: i64 = 30 * DAY_MS;
/// A sub-agent's answer is in its parent, so its own steps age sooner.
const SUBAGENT_IDLE_MS: i64 = 2 * DAY_MS;
/// The newest turns of an idle chat, kept whole. A sub-agent's chat and an
/// automation keep none: they are often one turn, and their messages and
/// answers stay in any case.
pub const KEPT_TURNS: usize = 2;

/// The number of these rules. Whoever switches the deletion on says yes to one
/// number. Count it up with every change that lets more go: the yes to the old
/// number then no longer counts.
pub const RULES: u32 = 1;

/// The limits the rules go by, kept with that yes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub compacted_ms: i64,
    pub idle_ms: i64,
    pub subagent_idle_ms: i64,
    pub kept_turns: usize,
    pub min_output_bytes: u64,
    pub min_transcript_bytes: u64,
    pub max_accounts: usize,
}

pub const LIMITS: Limits = Limits {
    compacted_ms: COMPACTED_MS,
    idle_ms: IDLE_MS,
    subagent_idle_ms: SUBAGENT_IDLE_MS,
    kept_turns: KEPT_TURNS,
    min_output_bytes: MIN_OUTPUT_BYTES,
    min_transcript_bytes: MIN_TRANSCRIPT_BYTES,
    max_accounts: cut_form::MAX_ACCOUNTS,
};

/// The custom type of the harness's compaction record.
const COMPACTION: &str = "compaction";
/// The status reason of a chat whose turn ended on a question to the person.
const AWAITING_ANSWER: &str = "awaiting answer";

/// Why a chat was left out of a clean-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Skip {
    Working,
    AwaitingAnswer,
    ParentBusy,
    E2e,
    Unreadable,
    Gone,
}

/// Why `meta`'s chat is left alone, by its own state and its `ancestors`'
/// (a parent that works may still read or resume its sub-agent).
pub fn skip_reason(meta: &SessionMeta, ancestors: &[SessionMeta]) -> Option<Skip> {
    if meta.kind == SessionKind::E2e {
        return Some(Skip::E2e);
    }
    busy(meta).or_else(|| {
        ancestors
            .iter()
            .any(|ancestor| busy(ancestor).is_some())
            .then_some(Skip::ParentBusy)
    })
}

/// A call held for an approval keeps its chat `working`.
fn busy(meta: &SessionMeta) -> Option<Skip> {
    if meta.status == SessionStatus::Working {
        return Some(Skip::Working);
    }
    (meta.status_reason.as_deref() == Some(AWAITING_ANSWER)).then_some(Skip::AwaitingAnswer)
}

/// Why an output may go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// The chat was compacted past it more than two days ago: no turn sends
    /// it any more. A hand-off to another harness still reads the whole path;
    /// the note in its place is enough there.
    Compacted,
    /// Nothing happened in the chat for 30 days, or 2 for a sub-agent's.
    Idle,
}

/// One output that may go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    pub rule: Rule,
    pub function_id: String,
    /// What its `content` and `details` take in the file.
    pub bytes: u64,
}

/// What [`Plan::judge`] says of one result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    /// Inline picture data in the result, which is never cut.
    pub image_bytes: u64,
    pub cut: Option<Cut>,
    /// What only stays because its function is not in [`readers`].
    pub unlisted: Option<Cut>,
}

/// What a clean-up would do to one chat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Survey {
    /// Superseded lines still in the chat's file.
    pub dead_bytes: u64,
    pub image_bytes: u64,
    pub cuts: Vec<Cut>,
    pub unlisted: Vec<Cut>,
}

impl Survey {
    pub fn count(&mut self, verdict: Verdict) {
        self.image_bytes += verdict.image_bytes;
        self.cuts.extend(verdict.cut);
        self.unlisted.extend(verdict.unlisted);
    }
}

/// The latest compaction record on `path`, which [`Plan::new`] needs whole.
pub fn latest_compaction<'a>(path: &[&'a EntrySummary]) -> Option<&'a str> {
    path.iter()
        .rev()
        .find(|entry| entry.custom_type.as_deref() == Some(COMPACTION))
        .map(|entry| &*entry.id)
}

/// The part of the path a compaction took out of the model's context.
struct Compacted {
    /// Path position of the first entry it kept.
    before: usize,
    /// When it was recorded, epoch ms.
    at: i64,
}

impl Compacted {
    /// `None` when the record is too young, or when it does not say where
    /// the context starts (no summary, or a boundary that is missing, of
    /// another shape or not on the path): the harness then sends the whole
    /// path, so all of it is still in use.
    fn of(path: &[&EntrySummary], record: &SessionEntry, now: i64) -> Option<Self> {
        let SessionEntry::Custom {
            id,
            timestamp,
            data,
            ..
        } = record
        else {
            return None;
        };
        if now.saturating_sub(*timestamp) <= COMPACTED_MS {
            return None;
        }
        let position = |wanted: &str| path.iter().position(|entry| &*entry.id == wanted);
        let recorded = position(id)?;
        let data = data.to_value().ok()?;
        if !data.get("summary").is_some_and(Value::is_string) {
            return None;
        }
        let before = match data.get("tail_start_entry_id")? {
            Value::Null => recorded,
            Value::String(tail) => position(tail)?.min(recorded),
            _ => return None,
        };
        Some(Self {
            before,
            at: *timestamp,
        })
    }
}

/// The rules for one chat, made from its index alone: the results are then
/// read and judged one by one, so their bodies are never all in memory.
pub struct Plan {
    /// The results on the path that are large enough to matter, with their
    /// stored size, oldest first.
    results: Vec<(String, u64)>,
    /// Their path positions.
    positions: HashMap<String, usize>,
    compacted: Option<Compacted>,
    idle: bool,
    /// Entries before this position are on another branch too.
    shared_before: usize,
    /// Entries from this position on are the last turns, if they are kept
    /// from the idle rule. What a compaction summarised is not kept for them.
    recent_from: usize,
}

impl Plan {
    /// `entries` is every entry of the chat, `path` its active path (oldest
    /// first) and `record` the entry [`latest_compaction`] names.
    /// `recent_from` is the path position the last [`KEPT_TURNS`] turns start
    /// at (see [`TurnBoundary`]), or the path's length for a chat that keeps
    /// none ([`keeps_last_turns`]).
    pub fn new(
        meta: &SessionMeta,
        entries: &[&EntrySummary],
        path: &[&EntrySummary],
        record: Option<&SessionEntry>,
        recent_from: usize,
        now: i64,
    ) -> Self {
        let on_path: HashMap<&str, usize> = path
            .iter()
            .enumerate()
            .map(|(position, entry)| (&*entry.id, position))
            .collect();
        let shared_before = entries
            .iter()
            .filter(|entry| !on_path.contains_key(&*entry.id))
            .filter_map(|entry| on_path.get(entry.parent_id.as_deref()?).copied())
            .max()
            .map_or(0, |branch_point| branch_point + 1);
        let mut results = Vec::new();
        let mut positions = HashMap::new();
        for (position, entry) in path.iter().enumerate() {
            if entry.role == Some(Role::FunctionResult) && entry.size >= MIN_OUTPUT_BYTES {
                results.push((entry.id.to_string(), entry.size));
                positions.insert(entry.id.to_string(), position);
            }
        }
        Self {
            results,
            positions,
            compacted: record.and_then(|record| Compacted::of(path, record, now)),
            idle: is_idle(meta, now),
            shared_before,
            recent_from,
        }
    }

    /// The results to read and [`Self::judge`], with their stored size.
    pub fn results(&self) -> &[(String, u64)] {
        &self.results
    }

    /// Whether `entry`, one of [`Self::results`], may lose its output.
    pub fn judge(&self, entry: &SessionEntry) -> Verdict {
        let SessionEntry::Message {
            id,
            timestamp,
            revision,
            message,
            ..
        } = entry
        else {
            return Verdict::default();
        };
        let AgentMessage::FunctionResult {
            function_id,
            content,
            details,
            is_error,
            timestamp: made,
            ..
        } = &**message
        else {
            return Verdict::default();
        };
        // An update may have come after the times stored: then there is none.
        let settled = (*revision == 0).then_some(*timestamp.max(made));
        let cut = self.rule(id, settled).and_then(|rule| {
            let bytes = removable(content, details, *is_error)?;
            Some(Cut {
                rule,
                function_id: function_id.clone(),
                bytes,
            })
        });
        let (cut, unlisted) = if readers::is_reader(function_id) {
            (cut, None)
        } else {
            (None, cut)
        };
        Verdict {
            image_bytes: image_bytes(content),
            cut,
            unlisted,
        }
    }

    /// The rule that lets the result `id` go. `settled` is when it was
    /// written, if known.
    fn rule(&self, id: &str, settled: Option<i64>) -> Option<Rule> {
        let position = *self.positions.get(id)?;
        if position < self.shared_before {
            return None;
        }
        // A command can start before a compaction and end after it: its
        // output was never summarised.
        let summarised = self.compacted.as_ref().is_some_and(|compacted| {
            position < compacted.before && settled.is_some_and(|at| at <= compacted.at)
        });
        if summarised {
            Some(Rule::Compacted)
        } else {
            (self.idle && position < self.recent_from).then_some(Rule::Idle)
        }
    }
}

fn is_idle(meta: &SessionMeta, now: i64) -> bool {
    let idle_after = if is_subagent(meta) {
        SUBAGENT_IDLE_MS
    } else {
        IDLE_MS
    };
    now.saturating_sub(meta.updated_at) > idle_after
}

/// Whether the last turns of `meta`'s chat are kept from the idle rule, so
/// that somebody has to look where they start. In a chat that is not idle the
/// rule lets nothing go.
pub fn keeps_last_turns(meta: &SessionMeta, now: i64) -> bool {
    let is_automation = meta.kind == SessionKind::Automation && meta.forked_from.is_none();
    is_idle(meta, now) && !is_subagent(meta) && !is_automation
}

/// A fork copies its source's kind and metadata, `parent_session_id`
/// included, but is a person's own chat.
fn is_subagent(meta: &SessionMeta) -> bool {
    meta.forked_from.is_none()
        && meta
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("parent_session_id"))
            .and_then(Value::as_str)
            .is_some_and(|parent| !parent.is_empty())
}

/// The bytes a result's output takes, or `None` when it stays whatever its
/// age and its function.
fn removable(content: &[ContentBlock], details: &RawJson, is_error: bool) -> Option<u64> {
    if is_error {
        return None;
    }
    let returned = returned_values(content, details)?;
    let already_cut = |value: &Value| value.get(OUTPUT_REMOVED).is_some();
    if returned
        .iter()
        .any(|value| already_cut(value) || must_stay(value))
        || cut_form::accounts(&returned).len() > cut_form::MAX_ACCOUNTS
    {
        return None;
    }
    let has_bytes =
        |block: &ContentBlock| matches!(block, ContentBlock::Text { text } if holds_bytes(text));
    if content.iter().any(has_bytes) {
        return None;
    }
    let content_bytes = serde_json::to_vec(content).ok()?.len();
    let bytes = (content_bytes + details.as_str().len()) as u64;
    (bytes >= MIN_OUTPUT_BYTES).then_some(bytes)
}

/// What the function returned, as far as it can be read: `details`, then each
/// text that is JSON (some agents leave a return only there). `None` when a
/// part of it is no text, or starts like a JSON object or an array of
/// objects, arrays or strings but does not read as one value (cut off, or a
/// value per line): what is not read could say that the call failed.
fn returned_values(content: &[ContentBlock], details: &RawJson) -> Option<Vec<Value>> {
    let mut values = vec![details.to_value().ok()?];
    for block in content {
        let ContentBlock::Text { text } = block else {
            return None;
        };
        let start = text.trim_start();
        let array = start.strip_prefix('[').map(str::trim_start);
        let is_json =
            start.starts_with('{') || array.is_some_and(|items| items.starts_with(['{', '[', '"']));
        if !is_json && array.is_none() {
            continue;
        }
        match serde_json::from_str(text) {
            Ok(value) => values.push(value),
            Err(_) if is_json || text.trim_end().ends_with("[truncated]") => return None,
            // A bracket, but no JSON: a log line, a Markdown link.
            Err(_) => {}
        }
    }
    Some(values)
}

/// The `status` words that say a step went well: `finished` is a background
/// job's, `ok` and `unset` are a trace's, the others are common in what a
/// command prints. With any other word (`killed`, `running`, `cancelled`, one
/// nobody here knows) the result stays.
const GOOD_STATUSES: [&str; 6] = [
    "completed",
    "finished",
    "ok",
    "succeeded",
    "success",
    "unset",
];

/// Whether `value` holds, at any depth, a step that failed or did not end (a
/// batch says so per item), or a picture, a stored file or other bytes.
fn must_stay(value: &Value) -> bool {
    match value {
        Value::String(text) => holds_bytes(text),
        Value::Array(items) => items.iter().any(must_stay),
        Value::Object(map) => map.iter().any(|(key, value)| {
            let here = match key.as_str() {
                // No exit code: killed, or still running.
                "exit_code" | "exitCode" => value.as_i64() != Some(0),
                "is_error" | "isError" | "timed_out" | "timedOut" => is_set(value),
                "error" => is_set(value) && value.as_str() != Some(""),
                "ok" | "success" => value.as_bool() == Some(false),
                "failed" => value.as_bool() == Some(true),
                "status" => match value {
                    Value::Bool(good) => !good,
                    // An exit code of 0, or an HTTP status: a server's error
                    // is a failed fetch. 1xx is no last answer, but 137 is the
                    // exit code of a command that was killed.
                    Value::Number(status) => status
                        .as_u64()
                        .is_none_or(|status| status != 0 && !(200..400).contains(&status)),
                    Value::String(status) => {
                        !GOOD_STATUSES.contains(&&*status.to_ascii_lowercase())
                    }
                    _ => false,
                },
                "attachment_id" => !value.is_null(),
                "type" => value.as_str() == Some("image"),
                "encoding" | "response_format" => value.as_str() == Some("base64"),
                _ => false,
            };
            here || must_stay(value)
        }),
        _ => false,
    }
}

/// Less base64 than this in all can be a few hashes or keys.
const MIN_BASE64_CHARS: usize = 512;
/// Base64 that is wrapped has lines of 64 or 76 characters. A name or a commit
/// hash (40) is shorter.
const MIN_BASE64_RUN: usize = 60;
/// In the base64 of random or compressed bytes about one character in 32 is
/// one of `/`, `_`, `-` and `=`. In a long path or a drawn line it is more than
/// one in this many.
const MIN_CHARS_PER_SEPARATOR: usize = 10;

/// Whether `text` holds a file or a picture as base64. A file that was read as
/// base64 leaves no other sign than one of these:
///
/// - a `data:` URI;
/// - one long run of base64 characters and line breaks. Quiet sound and white
///   pictures are full of `/`, so here the separators do not matter;
/// - enough long runs, whatever is between them (line numbers, indentation,
///   quotes). A list of long hashes looks the same and stays too.
fn holds_bytes(text: &str) -> bool {
    let is_separator = |c: char| matches!(c, '/' | '_' | '-' | '=');
    let is_base64 = |c: char| c.is_ascii_alphanumeric() || c == '+' || is_separator(c);
    let is_block = |run: &str| {
        run.len() >= MIN_BASE64_CHARS && run.lines().any(|line| line.len() >= MIN_BASE64_RUN)
    };
    let looks_like_base64 = |run: &&str| {
        run.len() >= MIN_BASE64_RUN
            && run.matches(is_separator).count() * MIN_CHARS_PER_SEPARATOR <= run.len()
    };
    let runs = text.split(|c: char| !is_base64(c));
    let base64: usize = runs.filter(looks_like_base64).map(str::len).sum();
    base64 >= MIN_BASE64_CHARS
        || text.contains(";base64,")
        || text
            .split(|c: char| !is_base64(c) && !matches!(c, '\r' | '\n'))
            .any(is_block)
}

fn is_set(value: &Value) -> bool {
    !matches!(value, Value::Null | Value::Bool(false))
}

fn image_bytes(content: &[ContentBlock]) -> u64 {
    content
        .iter()
        .map(|block| match block {
            ContentBlock::Image { data, .. } => data.len() as u64,
            ContentBlock::FunctionResult { content, .. } => image_bytes(content),
            _ => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 100 * DAY_MS;

    /// Prevents: rules that let more go deleting by a yes to the old ones. When
    /// this fails, count up [`RULES`], then write down here what is new.
    #[test]
    fn what_goes_belongs_to_the_number_of_the_rules() {
        use sha2::{Digest, Sha256};

        const CHANGED: &str = "what may go has changed: count up RULES";
        assert_eq!(RULES, 1);
        let limits = Limits {
            compacted_ms: 172_800_000,
            idle_ms: 2_592_000_000,
            subagent_idle_ms: 172_800_000,
            kept_turns: 2,
            min_output_bytes: 4_096,
            min_transcript_bytes: 1_073_741_824,
            max_accounts: 20,
        };
        assert_eq!(LIMITS, limits, "{CHANGED}");
        let base64 = (MIN_BASE64_CHARS, MIN_BASE64_RUN, MIN_CHARS_PER_SEPARATOR);
        assert_eq!(base64, (512, 60, 10), "{CHANGED}");
        assert_eq!(
            GOOD_STATUSES.join(" "),
            "completed finished ok succeeded success unset",
            "{CHANGED}"
        );
        assert_eq!(
            format!("{:x}", Sha256::digest(readers::READERS.join("\n"))),
            "29043bfa8dd0720c50b121e29b1f3774267b26d5ed501a3c4aea008f42fc3b46",
            "{CHANGED}"
        );
    }

    fn days_ago(days: i64) -> i64 {
        NOW - days * DAY_MS
    }

    fn meta(updated_at: i64, extra: Value) -> SessionMeta {
        let mut meta = json!({
            "session_id": "s", "title": "", "description": "", "status": "done",
            "created_at": 0, "updated_at": updated_at, "message_count": 0,
        });
        for (key, value) in extra.as_object().expect("an object") {
            meta[key] = value.clone();
        }
        serde_json::from_value(meta).expect("a session meta")
    }

    /// A chat last used `days` ago.
    fn used(days: i64) -> SessionMeta {
        meta(days_ago(days), json!({}))
    }

    /// Entries, each the child of the one before, and the number of the turn
    /// that runs.
    #[derive(Default)]
    struct Chat(Vec<Value>, u32);

    impl Chat {
        fn add(mut self, id: &str, at: i64, body: Value) -> Self {
            let parent = self.0.last().map(|entry| entry["id"].clone());
            let mut entry = json!({ "id": id, "parent_id": parent, "timestamp": at });
            for (key, value) in body.as_object().expect("an object") {
                entry[key] = value.clone();
            }
            self.0.push(entry);
            self
        }

        /// A message of the person's: a new turn, so an answer to the one
        /// before comes first.
        fn user(self, id: &str) -> Self {
            let chat = if self.0.is_empty() {
                self
            } else {
                self.answer(&format!("answer_before_{id}"))
            };
            chat.next_turn().steer(id)
        }

        fn next_turn(mut self) -> Self {
            self.1 += 1;
            self
        }

        fn origin(&self) -> Value {
            json!({ "turn_id": format!("t{}", self.1) })
        }

        /// An answer without a call, of the turn that runs.
        fn answer(self, id: &str) -> Self {
            let origin = self.origin();
            self.answer_from(id, origin)
        }

        fn answer_from(self, id: &str, origin: Value) -> Self {
            let message = json!({ "role": "assistant", "timestamp": 0, "stop_reason": "end",
                "model": "m", "provider": "p", "content": [{ "type": "text", "text": "done" }] });
            let entry = json!({ "kind": "message", "origin": origin, "message": message });
            self.add(id, 0, entry)
        }

        /// A message of the person's right after what is there.
        fn steer(self, id: &str) -> Self {
            self.user_from(&sent(id), Value::Null)
        }

        /// A user message the harness wrote into the turn that runs.
        fn nudge(self, id: &str) -> Self {
            let origin = self.origin();
            self.user_from(&sent(id), origin)
        }

        /// A notification, which starts a turn.
        fn notified(self, id: &str) -> Self {
            self.next_turn()
                .user_from(&sent(id), json!({ "notification": true }))
        }

        fn user_from(self, id: &str, origin: Value) -> Self {
            let message = json!({ "role": "user", "timestamp": 0,
                "content": [{ "type": "text", "text": "go on" }] });
            let entry = json!({ "kind": "message", "origin": origin, "message": message });
            self.add(id, 0, entry)
        }

        fn result(self, id: &str, at: i64, message: Value) -> Self {
            self.add(id, at, json!({ "kind": "message", "message": message }))
        }

        fn compaction(self, id: &str, at: i64, data: Value) -> Self {
            self.add(
                id,
                at,
                json!({ "kind": "custom", "custom_type": "compaction", "data": data }),
            )
        }

        /// What the rules let go on the path that ends at `leaf`.
        fn cuts_at(&self, meta: &SessionMeta, leaf: &str) -> Vec<(String, Rule)> {
            let entries: Vec<SessionEntry> = self
                .0
                .iter()
                .map(|entry| serde_json::from_value(entry.clone()).expect("an entry"))
                .collect();
            let summaries: Vec<EntrySummary> = entries
                .iter()
                .map(|entry| EntrySummary {
                    size: serde_json::to_string(entry).expect("serializes").len() as u64,
                    ..EntrySummary::of(entry)
                })
                .collect();
            let all: Vec<&EntrySummary> = summaries.iter().collect();
            let find = |id: &str| all.iter().copied().find(|entry| &*entry.id == id);
            let mut path = Vec::new();
            let mut next = find(leaf);
            while let Some(entry) = next {
                path.push(entry);
                next = entry.parent_id.as_deref().and_then(find);
            }
            path.reverse();
            let body = |id: &str| entries.iter().find(|entry| entry.id() == id);
            let record = latest_compaction(&path).and_then(body);
            let mut starts = turn_boundaries(&path).into_iter().filter(|boundary| {
                let read: Vec<SessionEntry> = boundary
                    .entry_ids()
                    .iter()
                    .filter_map(|id| body(id).cloned())
                    .collect();
                boundary.starts_turn(&read)
            });
            let recent_from = if keeps_last_turns(meta, NOW) {
                starts.nth(KEPT_TURNS - 1).map_or(0, |start| start.position)
            } else {
                path.len()
            };
            let plan = Plan::new(meta, &all, &path, record, recent_from, NOW);
            plan.results()
                .iter()
                .filter_map(|(id, _)| {
                    let cut = plan.judge(body(id).expect("a stored result")).cut?;
                    Some((id.clone(), cut.rule))
                })
                .collect()
        }

        fn cuts(&self, meta: &SessionMeta) -> Vec<(String, Rule)> {
            let leaf = self.0.last().expect("an entry")["id"].clone();
            self.cuts_at(meta, leaf.as_str().expect("an id"))
        }
    }

    /// The id of a message that an app of the person's sent.
    fn sent(id: &str) -> String {
        format!("e_idem_{id}")
    }

    fn cut(id: &str, rule: Rule) -> Vec<(String, Rule)> {
        vec![(id.to_string(), rule)]
    }

    fn nothing() -> Vec<(String, Rule)> {
        Vec::new()
    }

    /// `length` characters of plain words.
    fn words(length: usize) -> String {
        "word ".repeat(length / 5)
    }

    fn output(function_id: &str, details: Value) -> Value {
        json!({ "role": "function_result", "function_call_id": "c", "function_id": function_id,
            "content": [{ "type": "text", "text": words(5_000) }], "details": details,
            "is_error": false, "timestamp": 0 })
    }

    fn plain() -> Value {
        output("shell::exec", json!({ "exit_code": 0, "timed_out": false }))
    }

    /// An idle chat whose one result is before its last two turns.
    fn idle(message: Value) -> Chat {
        Chat::default()
            .user("u1")
            .result("r", 1, message)
            .user("u2")
            .user("u3")
    }

    #[track_caller]
    fn assert_stays(message: Value) {
        assert_eq!(
            idle(message.clone()).cuts(&used(40)),
            nothing(),
            "{message}"
        );
    }

    #[track_caller]
    fn assert_goes(message: Value) {
        let cuts = idle(message.clone()).cuts(&used(40));
        assert_eq!(cuts, cut("r", Rule::Idle), "{message}");
    }

    // -- what goes ------------------------------------------------------

    #[test]
    fn output_of_a_chat_idle_for_thirty_days_goes() {
        let chat = idle(plain());
        assert_eq!(chat.cuts(&used(31)), cut("r", Rule::Idle));
        assert_eq!(chat.cuts(&used(30)), nothing());
    }

    /// A sub-agent's chat is often one turn: keeping its last two would keep
    /// all of it. Only outputs go, and a failed step stays here too.
    #[test]
    fn output_of_a_sub_agent_idle_for_two_days_goes() {
        let failure = output("shell::exec", json!({ "exit_code": 1 }));
        let chat = Chat::default()
            .user("u1")
            .result("r", 1, plain())
            .result("failed", 1, failure);
        let child_of = |parent: &str, days: i64| {
            meta(
                days_ago(days),
                json!({ "metadata": { "parent_session_id": parent } }),
            )
        };
        assert_eq!(chat.cuts(&child_of("p", 3)), cut("r", Rule::Idle));
        assert_eq!(chat.cuts(&child_of("p", 2)), nothing());
        // In any other chat of one turn it stays. An empty parent is a root,
        // as everywhere.
        assert_eq!(chat.cuts(&used(40)), nothing());
        assert_eq!(chat.cuts(&child_of("", 40)), nothing());
        assert_eq!(idle(plain()).cuts(&child_of("", 3)), nothing());
    }

    /// Prevents: a chat a person forked off a sub-agent's losing output as if
    /// it were the sub-agent's own.
    #[test]
    fn a_fork_of_a_sub_agents_chat_is_a_persons() {
        let fork = |days: i64| {
            meta(
                days_ago(days),
                json!({ "forked_from": "s0", "metadata": { "parent_session_id": "p" } }),
            )
        };
        assert_eq!(idle(plain()).cuts(&fork(3)), nothing());
        assert_eq!(idle(plain()).cuts(&fork(31)), cut("r", Rule::Idle));
        let one_turn = Chat::default().user("u1").result("r", 1, plain());
        assert_eq!(one_turn.cuts(&fork(40)), nothing());
    }

    #[test]
    fn an_idle_automation_keeps_no_turns() {
        let chat = Chat::default().user("u1").result("r", 1, plain());
        let run = |days: i64| meta(days_ago(days), json!({ "kind": "automation" }));
        assert_eq!(chat.cuts(&run(31)), cut("r", Rule::Idle));
        assert_eq!(chat.cuts(&run(30)), nothing());
        // A fork of it is a person's chat.
        let fork = json!({ "kind": "automation", "forked_from": "s0" });
        assert_eq!(chat.cuts(&meta(days_ago(40), fork)), nothing());
    }

    /// `r1` before the tail, `r2` in it, a record `days` old.
    fn compacted(days: i64, data: Value) -> Chat {
        Chat::default()
            .user("u1")
            .result("r1", 1, plain())
            .user("u2")
            .result("r2", 1, plain())
            .compaction("c", days_ago(days), data)
            .user("u3")
            .user("u4")
    }

    #[test]
    fn output_a_compaction_summarised_goes_after_two_days() {
        let tail = json!({ "summary": "s", "tail_start_entry_id": sent("u2") });
        assert_eq!(
            compacted(3, tail.clone()).cuts(&used(0)),
            cut("r1", Rule::Compacted)
        );
        assert_eq!(compacted(2, tail).cuts(&used(0)), nothing());
        // Everything was summarised.
        let whole = json!({ "summary": "s", "tail_start_entry_id": null });
        assert_eq!(
            compacted(3, whole).cuts(&used(0)),
            [cut("r1", Rule::Compacted), cut("r2", Rule::Compacted)].concat()
        );
    }

    /// Prevents: a long chat with one prompt never freeing anything.
    #[test]
    fn output_a_compaction_summarised_goes_from_the_last_turns_too() {
        let whole = json!({ "summary": "s", "tail_start_entry_id": null });
        let chat = Chat::default()
            .user("u1")
            .result("r1", 1, plain())
            .compaction("c", days_ago(3), whole)
            .result("r2", days_ago(1), plain());
        assert_eq!(chat.cuts(&used(0)), cut("r1", Rule::Compacted));
    }

    // -- what stays -----------------------------------------------------

    /// The harness then sends the whole path, so all of it is still read.
    #[test]
    fn output_stays_when_the_compaction_has_no_usable_boundary() {
        for data in [
            json!({ "tail_start_entry_id": null }),
            json!({ "summary": null, "tail_start_entry_id": null }),
            json!({ "summary": "s" }),
            json!({ "summary": "s", "tail_start_entry_id": 3 }),
            json!({ "summary": "s", "tail_start_entry_id": "e_of_another_branch" }),
        ] {
            assert_eq!(
                compacted(3, data.clone()).cuts(&used(0)),
                nothing(),
                "{data}"
            );
        }
    }

    /// A command that started before a compaction and ended after it was not
    /// summarised, wherever its result is stored.
    #[test]
    fn output_that_ended_after_a_compaction_stays() {
        let whole = json!({ "summary": "s", "tail_start_entry_id": null });
        let stored_after = Chat::default()
            .user("u1")
            .compaction("c", days_ago(5), whole.clone())
            .result("r", days_ago(4), plain())
            .user("u2")
            .user("u3");
        assert_eq!(stored_after.cuts(&used(0)), nothing());

        let stored_before = |at: i64, message: Value| {
            Chat::default()
                .user("u1")
                .result("r", at, message)
                .compaction("c", days_ago(5), whole.clone())
                .user("u2")
                .user("u3")
        };
        assert_eq!(
            stored_before(days_ago(6), plain()).cuts(&used(0)),
            cut("r", Rule::Compacted)
        );
        assert_eq!(
            stored_before(days_ago(4), plain()).cuts(&used(0)),
            nothing()
        );
        let mut ended_later = plain();
        ended_later["timestamp"] = json!(days_ago(4));
        assert_eq!(
            stored_before(days_ago(6), ended_later).cuts(&used(0)),
            nothing()
        );
        // Updated since it was stored, no one knows when.
        let mut updated = stored_before(days_ago(6), plain());
        updated.0[1]["revision"] = json!(1);
        assert_eq!(updated.cuts(&used(0)), nothing());
    }

    #[test]
    fn a_failed_step_stays() {
        let mut errored = plain();
        errored["is_error"] = json!(true);
        assert_stays(errored);
        for details in [
            json!({ "exit_code": 1 }),
            // Killed, or still running.
            json!({ "exit_code": null }),
            json!({ "exitCode": 2 }),
            json!({ "exit_code": 0, "timed_out": true }),
            json!({ "jobs": [{ "exit_code": 0 }, { "exit_code": 137 }] }),
            json!({ "ok": false }),
            json!({ "success": false }),
            json!({ "error": "no such table" }),
        ] {
            assert_stays(output("shell::exec", details));
        }
        assert_goes(output("shell::exec", json!({ "ok": true, "error": null })));
    }

    /// Prevents: a job that was killed, or a word nobody listed, passing for a
    /// success.
    #[test]
    fn only_a_status_that_says_success_lets_a_result_go() {
        let job = |status: &str| {
            let job = json!({ "status": status, "exit_code": 0, "stdout": "" });
            output("shell::status", json!({ "job": job }))
        };
        for status in ["killed", "running", "failed", "error", "cancelled", "new"] {
            assert_stays(job(status));
        }
        for status in ["finished", "ok", "OK", "unset", "success"] {
            assert_goes(job(status));
        }
        let printed = |status: Value| output("shell::exec", json!({ "status": status }));
        for status in [json!(false), json!(1), json!(-1), json!(137), json!(404)] {
            assert_stays(printed(status));
        }
        for status in [json!(true), json!(0), json!(200), json!(304), Value::Null] {
            assert_goes(printed(status));
        }
        let request = |failed: bool| json!({ "entries": [{ "failed": failed }] });
        assert_stays(output("browser::network::read", request(true)));
        assert_goes(output("browser::network::read", request(false)));
    }

    #[test]
    fn a_failed_page_or_batch_item_stays() {
        for (function_id, details) in [
            ("browser::dynamic-fetch", json!({ "status": 500 })),
            ("browser::dynamic-fetch", json!({ "status": 404 })),
            (
                "coder::read-file",
                json!({ "results": [{ "success": true }, { "success": false }] }),
            ),
            (
                "coder::read-file",
                json!({ "results": [{ "error": { "code": "C211" } }] }),
            ),
        ] {
            assert_stays(output(function_id, details));
        }
        assert_goes(output("browser::dynamic-fetch", json!({ "status": 200 })));
        let read = json!({ "results": [{ "success": true, "error": null }] });
        assert_goes(output("coder::read-file", read));
    }

    /// `text` as the whole of a result.
    fn said(text: String) -> Value {
        let mut message = output("shell::exec", Value::Null);
        message["content"][0]["text"] = json!(text);
        message
    }

    #[test]
    fn a_failed_step_stays_when_only_its_text_says_so() {
        let returned = |code: i64| json!({ "exit_code": code, "stdout": words(5_000) }).to_string();
        assert_stays(said(returned(1)));
        assert_goes(said(returned(0)));
    }

    /// Prevents: a failure in a part the rules cannot read going unseen.
    #[test]
    fn json_that_does_not_read_as_one_value_stays() {
        let start = format!("{{\"stdout\": \"{}", words(5_000));
        assert_stays(said(start.clone()));
        assert_stays(said(format!("{start}\n… [truncated]")));
        assert_stays(said(format!("[{start}\n… [truncated]")));
        let line = json!({ "stdout": words(5_000) });
        assert_stays(said(format!("{line}\n{}", json!({ "exit_code": 1 }))));
        for start in ["[{\"a\": 1},", "[\n  \"a\",", "[ [1, 2],"] {
            assert_stays(said(format!("{start} {}", words(5_000))));
        }
        // A bracket that never was JSON is only text.
        assert_goes(said(format!("[INFO] {}", words(5_000))));
        assert_goes(said(format!("[a link](b.md) {}", words(5_000))));
        assert_goes(said(format!("{}\n… [truncated]", words(5_000))));
    }

    /// `text` in a text block, and as a field of the return.
    fn both(text: &str) -> [Value; 2] {
        let field = output("coder::read-file", json!({ "content": text }));
        [said(format!("{} {text}", words(5_000))), field]
    }

    #[test]
    fn bytes_as_base64_stay() {
        let line = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9Q";
        assert_eq!(line.len(), 64);
        for bytes in [
            line.repeat(8),
            // Wrapped, with whatever is between the lines.
            [line; 8].join("\n"),
            [line; 8].join("\r\n"),
            [line; 8].join("\n    "),
            [line; 8].join("\n    12\t"),
            [line; 8].join("\n    12→"),
            [line; 8].join("\",\n\""),
            [line; 8].join("\\n"),
            // White pixels: mostly separators.
            "////".repeat(200),
            [&*"/".repeat(76); 10].join("\n"),
            "<img src=\"data:image/png;base64,iVBORw0KGgo=\">".to_string(),
        ] {
            for message in both(&bytes) {
                assert_stays(message);
            }
        }
        for details in [
            json!({ "response_format": "base64", "body": "iVBORw0KGgo=" }),
            json!({ "encoding": "base64", "content": "iVBORw0KGgo=" }),
        ] {
            assert_stays(output("coder::read-file", details));
        }
    }

    #[test]
    fn text_that_only_looks_a_little_like_base64_goes() {
        let line = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9Q";
        let hash = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(hash.len(), 40);
        let rule = "=".repeat(200);
        let path = "Users/me/Desktop/Projects/app/src/components/chat/history/MessageList";
        assert!(path.len() >= MIN_BASE64_RUN);
        for text in [
            // One character short.
            line.repeat(8)[1..].to_string(),
            [hash; 200].join("\n"),
            ["src/cleanup/readers"; 200].join("\n"),
            [rule.as_str(); 3].join("\n| a table |\n"),
            [path; 200].join(".tsx\n"),
        ] {
            for message in both(&text) {
                assert_goes(message);
            }
        }
    }

    #[test]
    fn a_result_of_a_function_that_is_not_listed_stays_and_is_counted() {
        let id = "mcp::linear::save_issue";
        assert_stays(output(id, Value::Null));
        let chat = idle(output(id, Value::Null));
        let entry: SessionEntry = serde_json::from_value(chat.0[1].clone()).expect("an entry");
        let judged = |days: i64| {
            let plan = Plan {
                results: Vec::new(),
                positions: HashMap::from([("r".to_string(), 1)]),
                compacted: None,
                idle: days > 30,
                shared_before: 0,
                recent_from: 2,
            };
            plan.judge(&entry)
        };
        let unlisted = judged(40).unlisted.expect("counted");
        assert_eq!((unlisted.rule, &*unlisted.function_id), (Rule::Idle, id));
        assert!(unlisted.bytes > 5_000);
        // What stays for another reason too is not the list's.
        assert_eq!(judged(1), Verdict::default());
    }

    /// [`plain`] with `block` after its text.
    fn with_block(block: Value) -> Value {
        let mut message = plain();
        let content = message["content"].as_array_mut().expect("blocks");
        content.push(block);
        message
    }

    #[test]
    fn a_result_with_a_picture_or_a_file_stays_and_its_picture_is_counted() {
        let image = json!({ "type": "image", "mime": "image/png", "data": "A".repeat(6_000) });
        let file = json!({ "type": "file", "attachment_id": "a_1", "name": "n",
            "mime": "application/pdf", "size": 1 });
        for block in [image.clone(), file] {
            assert_stays(with_block(block));
        }
        assert_stays(output("shell::exec", json!({ "attachment_id": "a_1" })));
        assert_stays(output("shell::exec", json!({ "content": [image.clone()] })));

        let message = with_block(image);
        let entry: SessionEntry = serde_json::from_value(json!({ "kind": "message", "id": "r",
            "parent_id": null, "timestamp": 1, "message": message }))
        .expect("an entry");
        let summary = EntrySummary {
            size: 12_000,
            ..EntrySummary::of(&entry)
        };
        let plan = Plan::new(&used(40), &[&summary], &[&summary], None, 1, NOW);
        let verdict = plan.judge(&entry);
        assert_eq!((verdict.image_bytes, verdict.cut), (6_000, None));
    }

    #[test]
    fn an_output_under_four_kilobytes_stays() {
        let mut message = plain();
        message["content"][0]["text"] = json!(words(3_000));
        assert_stays(message);
        // The entry is larger than its output: the output decides.
        let mut message = plain();
        message["content"][0]["text"] = json!(words(3_000));
        message["function_call_id"] = json!("c".repeat(3_000));
        assert_stays(message);
    }

    #[test]
    fn the_last_two_turns_stay() {
        let chat = Chat::default()
            .user("u1")
            .result("r1", 1, plain())
            .user("u2")
            .result("r2", 1, plain())
            .user("u3")
            .result("r3", 1, plain());
        assert_eq!(chat.cuts(&used(40)), cut("r1", Rule::Idle));
        // A chat of two turns is all last turns.
        let short = Chat::default()
            .user("u1")
            .result("r1", 1, plain())
            .user("u2");
        assert_eq!(short.cuts(&used(40)), nothing());
    }

    /// A result in the first of two turns of the person's: it goes as soon as
    /// anything after it is taken for a third.
    fn two_turns() -> Chat {
        Chat::default()
            .user("u1")
            .result("r1", 1, plain())
            .user("u2")
            .result("r2", 1, plain())
            .answer("a2")
    }

    #[test]
    fn a_third_turn_lets_the_first_one_go() {
        let chat = two_turns().user("u3");
        assert_eq!(chat.cuts(&used(40)), cut("r1", Rule::Idle));
        // Also when it was answered.
        let chat = chat.answer("a3");
        assert_eq!(chat.cuts(&used(40)), cut("r1", Rule::Idle));
    }

    #[test]
    fn a_nudge_is_no_turn() {
        let chat = two_turns().nudge("n1").answer("a3").nudge("n2");
        assert_eq!(chat.cuts(&used(40)), nothing());
        let chat = chat.answer("a4");
        assert_eq!(chat.cuts(&used(40)), nothing());
        // The one that resumes a failed turn in a new one is no message of
        // the person's either.
        let chat = chat.next_turn().nudge("n3").answer("a5");
        assert_eq!(chat.cuts(&used(40)), nothing());
    }

    /// Prevents: questions nobody answered, whose defaults start turns, pushing
    /// the person's own turns out.
    #[test]
    fn a_message_the_harness_sent_is_no_turn_of_the_persons() {
        for id in [
            "e_idem_ask~3As~2Fq1",
            "e_idem_ask-expiry~3As~2Fq1",
            // Without a key, as a side chat's summary is asked for.
            "e_q_1",
            // A copy in a fork.
            "e_0193",
        ] {
            let chat = two_turns().next_turn().user_from(id, Value::Null);
            assert_eq!(chat.cuts(&used(40)), nothing(), "{id}");
            let chat = chat.answer("a3");
            assert_eq!(chat.cuts(&used(40)), nothing(), "{id}");
        }
        let chat = two_turns().user("asked").answer("a3");
        assert_eq!(chat.cuts(&used(40)), cut("r1", Rule::Idle));
    }

    #[test]
    fn a_message_sent_into_a_running_turn_is_no_turn() {
        let after_text = two_turns()
            .steer("s1")
            .answer("a3")
            .steer("s2")
            .steer("s3")
            .answer("a4");
        assert_eq!(after_text.cuts(&used(40)), nothing());
        let after_a_result = two_turns()
            .result("r3", 1, plain())
            .steer("s1")
            .answer("a3");
        assert_eq!(after_a_result.cuts(&used(40)), nothing());
    }

    #[test]
    fn a_notification_is_no_turn_of_the_persons() {
        let chat = two_turns().notified("n1").answer("a3");
        assert_eq!(chat.cuts(&used(40)), nothing());
        // Nor does it hide the turn after it.
        let chat = chat.user("u3").answer("a4");
        assert_eq!(chat.cuts(&used(40)), cut("r1", Rule::Idle));
    }

    /// Prevents: turns counted by guess in a chat whose writer names none.
    #[test]
    fn answers_that_do_not_name_their_turn_start_none() {
        let unnamed = || {
            Chat::default()
                .steer("u1")
                .result("r1", 1, plain())
                .answer_from("a1", Value::Null)
                .steer("u2")
                .answer_from("a2", json!({ "agent": "x" }))
                .steer("u3")
        };
        assert_eq!(unnamed().answer("a3").cuts(&used(40)), nothing());
        let chat = unnamed().answer_from("a3", Value::Null).steer("u4");
        assert_eq!(chat.cuts(&used(40)), nothing());
    }

    #[test]
    fn a_result_of_another_branch_stays() {
        let mut chat = Chat::default()
            .user("u1")
            .result("shared", 1, plain())
            .user("u2")
            .result("own", 1, plain())
            .user("u3")
            .user("u4")
            .result("other", 1, plain());
        // The other branch leaves the path at `shared`.
        chat.0.last_mut().expect("an entry")["parent_id"] = json!("shared");
        assert_eq!(chat.cuts_at(&used(40), &sent("u4")), cut("own", Rule::Idle));
    }

    #[test]
    fn a_chat_in_use_is_skipped() {
        let idle = used(40);
        let with = |extra: Value| meta(days_ago(40), extra);
        let working = with(json!({ "status": "working", "status_reason": "waiting for approval" }));
        let asking = with(json!({ "status": "done", "status_reason": "awaiting answer" }));
        let below = |ancestors: &[&SessionMeta]| {
            let ancestors: Vec<SessionMeta> = ancestors.iter().copied().cloned().collect();
            skip_reason(&idle, &ancestors)
        };
        assert_eq!(below(&[&idle]), None);
        assert_eq!(skip_reason(&working, &[]), Some(Skip::Working));
        assert_eq!(skip_reason(&asking, &[]), Some(Skip::AwaitingAnswer));
        assert_eq!(below(&[&idle, &working]), Some(Skip::ParentBusy));
        assert_eq!(below(&[&asking]), Some(Skip::ParentBusy));
        assert_eq!(
            skip_reason(&with(json!({ "kind": "e2e" })), &[]),
            Some(Skip::E2e)
        );
    }
}
