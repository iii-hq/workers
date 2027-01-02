//! `memory::conversations`: a bank's past conversations, searched for what
//! was said. One `session::search` filtered on the bank the hook stamped on
//! each turn, whose hits must carry the server's proof of that filter, then
//! one `session::get-message` per kept hit. A line's ids read the
//! conversation around it, held to the same bank stamps. Each line is
//! redacted whole before it is cut, so a secret never leaves half-visible.

use std::future::Future;
use std::time::{Duration, Instant};

use futures_util::{StreamExt, stream};
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::source::{READ_TOTAL, Stop, TURN_PAGES, pages};
use super::{PAGE_SIZE, parse_entry, session_code, session_page};
use crate::deps::Deps;
use crate::error::MemoryError;
use crate::scope::Caller;
use crate::store::Store;

/// Lines returned when `limit` is omitted, and the most one call returns.
const DEFAULT_LIMIT: u32 = 5;
const MAX_LIMIT: u32 = 10;
/// Hits asked of `session::search` (one per session).
const HITS: usize = 20;
/// Hits asked when the bank was deleted before: session-manager's maximum,
/// so sessions from before the deletion do not crowd out newer ones.
const CUTOFF_HITS: usize = 100;
/// The whole call, the search and every read.
const TOTAL_MS: u64 = 10_000;
/// Reads in flight at once.
const READS: usize = 4;
/// A longer line is cut to a window of this many characters.
const LINE_CHARS: usize = 1_000;
/// Characters a window keeps before the query word it opens on.
const LEAD_CHARS: usize = 200;
/// Characters of JSON a reading around a line returns, and one message's
/// share of text.
const AROUND_CHARS: usize = 12_000;
const AROUND_LINE_CHARS: usize = 500;
/// Said with the lines of a search: an agent calls it without having read
/// its description.
const HINT: &str = "Each line is one message of its conversation. If it does not hold the answer, \
     call memory::conversations with its session_id and entry_id to read the conversation \
     around it.";
/// Said with a search that found nothing: one word too many empties it.
const EMPTY_HINT: &str = "No past conversation holds all of these words. Before you answer that it \
     was not said, search again with one word at a time, the most distinctive first, or with \
     another word for the same thing.";

/// [`EMPTY_HINT`] in a bank created again after a deletion.
const ARCHIVED_LEFT_OUT: &str = "No past conversation outside the archive holds all of these \
     words. Search again with fewer or other words, or with archived: \"only\" to look there too.";
pub const SEARCHED: &str = "session-search";
pub const UNAVAILABLE: &str = "session-search-unavailable";

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArchivedFilter {
    Any,
    Only,
    Exclude,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConversationsRequest {
    /// 2 to 5 distinctive words, each matched (as a word's start or a
    /// typo away) somewhere in a session's messages of the bank; its line
    /// is the session's best message, which may hold only some of them.
    /// Required to search; not used with `session_id` and `entry_id`.
    #[serde(default)]
    pub query: String,
    /// With `entry_id`, both from one line of a search: read that
    /// conversation around the line instead of searching.
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub entry_id: Option<String>,
    /// Bank whose conversations are searched; omitted: the calling turn's
    /// bank, else the configured default. From a turn, only its own bank.
    #[serde(default)]
    pub bank: Option<String>,
    /// Lines a search returns, 1 to 10 (default 5).
    #[serde(default)]
    pub limit: Option<u32>,
    /// Archived chats are left out and counted by default. Use `any` to
    /// include them, `only` for archived chats or `exclude` to skip the count.
    #[serde(default)]
    pub archived: Option<ArchivedFilter>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConversationsResponse {
    pub bank: String,
    /// `session-search`: the search or the reading ran, and no lines means
    /// no match. `session-search-unavailable`: session-manager did not
    /// answer in time, or cannot filter by bank; no lines then says nothing.
    pub retrieval: String,
    pub lines: Vec<ConversationLine>,
    /// Matching archived chats left out of a search, when known and nonzero.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_matches: Option<u64>,
    /// What to do next: after a search with lines, how to read around one;
    /// after one that found nothing, to try fewer words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<&'static str>,
}

/// One message quoted from a past conversation: not a memory.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ConversationLine {
    /// Absent, like `entry_id`, when one conversation is read around a line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    /// `user` or `assistant`.
    pub role: String,
    /// When it was written, `YYYY-MM-DD Weekday HH:MM` in local time.
    pub date: String,
    /// The message's text, redacted; past 1,000 characters, a window of
    /// 1,000 around the query's longest word, with `…` where it was cut.
    /// Read around a line: its first 500 characters.
    pub text: String,
}

pub async fn conversations(
    deps: &Deps,
    req: ConversationsRequest,
) -> Result<ConversationsResponse, MemoryError> {
    let query = req.query.trim();
    // Some models fill every field: an empty id is an absent one.
    let given = |id: Option<String>| id.filter(|id| !id.is_empty());
    let place = match (given(req.session_id), given(req.entry_id)) {
        (Some(session_id), Some(entry_id)) => Some((session_id, entry_id)),
        (None, None) => None,
        _ => {
            return Err(MemoryError::InvalidInput(
                "session_id and entry_id go together, both from one line".into(),
            ));
        }
    };
    if query.is_empty() && place.is_none() {
        return Err(MemoryError::InvalidInput("query must not be empty".into()));
    }
    let limit = req.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(MemoryError::InvalidInput(format!(
            "limit must be 1 to {MAX_LIMIT}"
        )));
    }
    if let Some(bank) = &req.bank {
        crate::store::validate_name(bank)?;
    }
    let caller = Caller::from_baggage();
    let bank = search_bank(deps, &caller, req.bank).await?;
    // A turn's bank is stamped on its messages before anything creates it.
    if caller.session_id.is_none() && bank != deps.config().await.default_bank {
        deps.store().await.bank(&bank).await?;
    }
    let own = caller.session_id.as_deref();
    let store = deps.store().await;
    if let Some((session_id, entry_id)) = place {
        let (retrieval, lines) = around(deps, &bank, own, &store, &session_id, &entry_id).await?;
        return Ok(ConversationsResponse {
            bank,
            retrieval: retrieval.into(),
            lines,
            archived_matches: None,
            hint: None,
        });
    }
    let call = |function_id: &'static str, payload: Value| {
        session_page(&deps.iii, function_id, payload, TOTAL_MS)
    };
    let leaves_out = req.archived.is_none();
    let found = tokio::time::timeout(
        Duration::from_millis(TOTAL_MS),
        search(
            &bank,
            query,
            limit as usize,
            own,
            &store,
            req.archived,
            call,
        ),
    )
    .await;
    let (retrieval, lines, archived_matches) =
        found.unwrap_or(Ok((UNAVAILABLE, Vec::new(), None)))?;
    // [`around`] reads nothing in a bank created again after a deletion.
    let readable = matches!(store.deleted_at(&bank), Ok(None));
    // Deleted while the search ran: what it counted is from before.
    let archived_matches = archived_matches.filter(|_| readable);
    Ok(ConversationsResponse {
        bank,
        retrieval: retrieval.into(),
        archived_matches,
        hint: if archived_matches.is_some() && lines.is_empty() {
            Some("Archived chats match. Search again with archived: \"only\" to read them.")
        } else if !readable && leaves_out && retrieval == SEARCHED && lines.is_empty() {
            // The same words whether or not one matched.
            Some(ARCHIVED_LEFT_OUT)
        } else {
            hint(retrieval, &lines, readable)
        },
        lines,
    })
}

fn hint(retrieval: &str, lines: &[ConversationLine], readable: bool) -> Option<&'static str> {
    if lines.is_empty() {
        return (retrieval == SEARCHED).then_some(EMPTY_HINT);
    }
    readable.then_some(HINT)
}

/// Whether the search covers the session of this `meta` record, by its
/// `kinds` and `roots` filters. A fork of a sub-agent's session keeps its
/// `spawned_by`.
fn covered(meta: &Value) -> bool {
    super::extracts(meta.get("kind").and_then(Value::as_str))
        && meta["metadata"].get("spawned_by").is_none()
}

/// `bank`'s lines of one past conversation around `entry_id`: a session the
/// search covers, and not `own_session`.
async fn around(
    deps: &Deps,
    bank: &str,
    own_session: Option<&str>,
    store: &Store,
    session_id: &str,
    entry_id: &str,
) -> Result<(&'static str, Vec<ConversationLine>), MemoryError> {
    let no_line = || {
        MemoryError::InvalidInput(
            "session_id and entry_id must be those of a line this function returned".into(),
        )
    };
    if own_session == Some(session_id) {
        return Err(no_line());
    }
    match crate::scope::session_meta(&deps.iii, session_id.to_string()).await {
        Ok(Some(meta)) if covered(&meta) => {}
        Ok(_) => return Err(no_line()),
        Err(_) => return Ok((UNAVAILABLE, Vec::new())),
    }
    // shortcut: a page carries no stored time to hold against the deletion of
    // a bank of this name; read each kept entry with session::get-message if
    // a bank created again must be read too.
    if !matches!(store.deleted_at(bank), Ok(None)) {
        return Ok((UNAVAILABLE, Vec::new()));
    }
    let deadline = Instant::now() + READ_TOTAL;
    // The active path, then the branch that ends on the line, as a search
    // finds a message on any branch. A user's line that ends its branch is
    // left out: the reply that would stamp it is not there.
    for from in [None, Some(entry_id)] {
        let mut items = Vec::new();
        let payload = json!({
            "session_id": session_id, "from_entry_id": from, "roles": ["user", "assistant"],
            "include_image_data": false, "limit": PAGE_SIZE,
        });
        let read = pages(&deps.iii, deadline, payload, TURN_PAGES, |page| {
            items.extend_from_slice(page);
            true
        });
        let whole = match read.await {
            Ok(()) => true,
            // shortcut: a path is read from its root, so past 3,000 messages
            // only a line among the first is found; page from the line if
            // sessions get that long.
            Err(Stop::Missing("too_long")) => false,
            Err(Stop::Missing("session_not_found" | "entry_not_found")) => return Err(no_line()),
            Err(_) => return Ok((UNAVAILABLE, Vec::new())),
        };
        if let Some(at) = items.iter().position(|item| item["entry_id"] == entry_id) {
            return Ok((SEARCHED, nearby(&items, at, bank)));
        }
        if !whole && from.is_some() {
            return Ok((UNAVAILABLE, Vec::new()));
        }
    }
    Err(no_line())
}

/// What `items` (a path, oldest first) says around `items[at]` in `bank`, in
/// the order it was said. The line comes first for the room, then the user's
/// messages, then the nearest: the user's are few and short, and the fact is
/// often far from the line.
fn nearby(items: &[Value], at: usize, bank: &str) -> Vec<ConversationLine> {
    let mut stamped = false;
    let mut kept = Vec::new();
    // Backwards: a person's message takes the stamp of the reply that answers
    // it on this path, as `session::search` reads it.
    for (i, item) in items.iter().enumerate().rev() {
        let Some((_, role, text, ts)) = parse_entry(item) else {
            continue;
        };
        if role == "assistant" {
            stamped = item.pointer("/origin/memory_bank").and_then(Value::as_str) == Some(bank);
        }
        if !stamped || !(role == "user" || role == "assistant") {
            continue;
        }
        if let Some(text) = quote(&text) {
            let mut cut: String = text.chars().take(AROUND_LINE_CHARS).collect();
            if cut.len() < text.len() {
                cut.push('…');
            }
            kept.push((i, spoken(None, role, ts, cut)));
        }
    }
    kept.sort_by_key(|(i, line)| (*i != at, line.role != "user", i.abs_diff(at), *i < at));
    let mut room = AROUND_CHARS;
    let fits = kept
        .iter()
        .take_while(|(_, line)| {
            let chars = serde_json::to_string(line).map_or(usize::MAX, |json| json.chars().count());
            let fits = chars <= room;
            room = room.saturating_sub(chars);
            fits
        })
        .count();
    kept.truncate(fits);
    kept.sort_by_key(|(i, _)| *i);
    kept.into_iter().map(|(_, line)| line).collect()
}

/// A message's text as a quote, redacted; `None` for an empty one or an
/// injected `<memory …>` block.
fn quote(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty() && !text.starts_with("<memory ")).then(|| crate::redact::redact(text).text)
}

fn spoken(ids: Option<(String, String)>, role: String, ts: u64, text: String) -> ConversationLine {
    let (session_id, entry_id) = ids.unzip();
    ConversationLine {
        session_id,
        entry_id,
        role,
        date: crate::types::local_date(ts, "%Y-%m-%d %A %H:%M"),
        text,
    }
}

/// Outside a turn: `explicit`, else the default bank. From a turn: only the
/// turn's own bank, and never from an automation or test session.
async fn search_bank(
    deps: &Deps,
    caller: &Caller,
    explicit: Option<String>,
) -> Result<String, MemoryError> {
    let Some(session_id) = caller.session_id.as_deref() else {
        return crate::scope::request_bank(deps, explicit).await;
    };
    let own = crate::scope::own_bank(
        deps,
        session_id,
        "search past conversations",
        "searches only its own",
    )
    .await?;
    match explicit {
        Some(bank) if bank != own.bank => Err(crate::scope::not_from_a_turn(format_args!(
            "searching the conversations of bank `{bank}` (this turn's bank is `{}`)",
            own.bank
        ))),
        _ => Ok(own.bank),
    }
}

/// The lines of `bank`'s conversations that match `query`, in search order,
/// skipping `own_session` and, when `store` holds a deleted bank of this
/// name, every message stored at or before its latest deletion: hits are
/// read in order until `limit` lines are kept, so a dropped hit never hides
/// a later one; `call` is one session-manager call.
async fn search<C, F>(
    bank: &str,
    query: &str,
    limit: usize,
    own_session: Option<&str>,
    store: &Store,
    archived: Option<ArchivedFilter>,
    call: C,
) -> Result<(&'static str, Vec<ConversationLine>, Option<u64>), MemoryError>
where
    C: Fn(&'static str, Value) -> F,
    F: Future<Output = Result<Value, Error>>,
{
    let unavailable = Ok((UNAVAILABLE, Vec::new(), None));
    // Sessions keep a deleted bank's stamp: a bank created again under its
    // name must not read them, so an unknown cut searches nothing.
    let cutoff = match store.deleted_at(bank) {
        Ok(cutoff) => cutoff,
        Err(e) => {
            tracing::warn!(bank, error = %e, "unreadable .trash: conversations not searched");
            return unavailable;
        }
    };
    let mut payload = json!({
        "query": query, "limit": if cutoff.is_some() { CUTOFF_HITS } else { HITS },
        "kinds": ["user"], "roots": true,
        "origin": { "memory_bank": bank },
    });
    match &archived {
        Some(filter) => payload["archived"] = json!(filter),
        None => {
            payload["archived"] = json!(ArchivedFilter::Exclude);
            payload["count_archived"] = json!(true);
        }
    }
    let reply = call("session::search", payload).await;
    let reply = match reply {
        Ok(reply) => reply,
        Err(e) if session_code(&e, "session/invalid_request") => {
            return Err(MemoryError::InvalidInput(format!("session::search: {e}")));
        }
        Err(_) => return unavailable,
    };
    let Some(hits) = proven(&reply, bank, cutoff) else {
        return unavailable;
    };
    let hits = hits
        .into_iter()
        .filter(|(session_id, _)| Some(session_id.as_str()) != own_session);
    let call = &call;
    let mut reads = stream::iter(hits)
        .map(|(session_id, entry_id)| async move {
            let payload = json!({
                "session_id": session_id, "entry_id": entry_id, "include_image_data": false,
            });
            match call("session::get-message", payload).await {
                Ok(reply) => Ok(line(&reply, bank, query, cutoff, session_id, entry_id)),
                Err(e)
                    if session_code(&e, "session/not_found")
                        || session_code(&e, "session/entry_not_found") =>
                {
                    Ok(None)
                }
                Err(e) => Err(e),
            }
        })
        .buffered(READS);
    let (mut lines, mut failed) = (Vec::new(), false);
    while let Some(read) = reads.next().await {
        match read {
            Ok(Some(line)) => lines.push(line),
            Ok(None) => {}
            Err(_) => failed = true,
        }
        if lines.len() == limit {
            break;
        }
    }
    // No line and a failed read says nothing about a match.
    if failed && lines.is_empty() {
        return unavailable;
    }
    // It counts what predates a bank's deletion too, which stays untold.
    let archived_matches = reply["archived_matches"]
        .as_u64()
        .filter(|&n| n > 0 && cutoff.is_none() && archived.is_none());
    Ok((SEARCHED, lines, archived_matches))
}

/// The `(session_id, entry_id)` of each hit the server proved is `bank`'s,
/// in search order, but for a session last updated at or before `cutoff`.
/// `None` when the reply proves nothing: it is malformed, or a hit has no
/// `snippet.origin`, as from a session-manager too old to filter, which
/// searched every bank.
fn proven(reply: &Value, bank: &str, cutoff: Option<u64>) -> Option<Vec<(String, String)>> {
    let mut kept = Vec::new();
    for hit in reply.get("results")?.as_array()? {
        let origin = hit.pointer("/snippet/origin").filter(|o| !o.is_null())?;
        if origin.get("memory_bank").and_then(Value::as_str) != Some(bank) {
            continue;
        }
        let updated_at = hit.get("updated_at").and_then(Value::as_u64);
        if cutoff.is_some_and(|cutoff| updated_at.is_some_and(|at| at <= cutoff)) {
            continue;
        }
        let session_id = hit.get("session_id").and_then(Value::as_str);
        let entry_id = hit.pointer("/snippet/entry_id").and_then(Value::as_str);
        if let (Some(session_id), Some(entry_id)) = (session_id, entry_id) {
            kept.push((session_id.to_string(), entry_id.to_string()));
        }
    }
    Some(kept)
}

/// A `session::get-message` reply as a line; `None` for no entry, a notice
/// (a user-role entry the harness or a bot wrote), an injected `<memory …>`
/// block, an empty message, any other role, an assistant entry another
/// bank's turn wrote, or, with a `cutoff`, an entry session-manager stored
/// at or before it (its own `timestamp`, not the sender's message one).
fn line(
    reply: &Value,
    bank: &str,
    query: &str,
    cutoff: Option<u64>,
    session_id: String,
    entry_id: String,
) -> Option<ConversationLine> {
    let entry = reply.get("entry")?;
    let written = entry.get("timestamp").and_then(Value::as_u64);
    if cutoff.is_some_and(|cutoff| written.is_none_or(|at| at <= cutoff)) {
        return None;
    }
    let item =
        json!({"entry_id": entry["id"], "message": entry["message"], "origin": entry["origin"]});
    let (_, role, text, ts) = parse_entry(&item)?;
    let stamped = entry.pointer("/origin/memory_bank").and_then(Value::as_str) == Some(bank);
    if !(role == "user" || (role == "assistant" && stamped)) {
        return None;
    }
    let text = window(&quote(&text)?, query);
    Some(spoken(Some((session_id, entry_id)), role, ts, text))
}

/// `text` whole up to [`LINE_CHARS`] characters; past that, that many
/// characters opening at most [`LEAD_CHARS`] before the first occurrence of
/// the query's longest word, case ignored (at the head when `text` lacks it:
/// it may sit in a redacted span; earlier when the word is near the end, so
/// the window stays full), with `…` where it was cut.
fn window(text: &str, query: &str) -> String {
    let chars = text.chars().count();
    if chars <= LINE_CHARS {
        return text.to_string();
    }
    let anchor = query
        .split(|c: char| !c.is_alphanumeric())
        .rev()
        .max_by_key(|word| word.chars().count())
        .and_then(|word| {
            regex::RegexBuilder::new(&regex::escape(word))
                .case_insensitive(true)
                .build()
                .ok()
        })
        .and_then(|word| word.find(text))
        .map_or(0, |at| text[..at.start()].chars().count());
    let start = anchor.saturating_sub(LEAD_CHARS).min(chars - LINE_CHARS);
    let mut cut: String = text.chars().skip(start).take(LINE_CHARS).collect();
    if start > 0 {
        cut.insert(0, '…');
    }
    if start + LINE_CHARS < chars {
        cut.push('…');
    }
    cut
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::config::WorkerConfig;
    use crate::scope::Resolved;

    /// A `session::search` hit whose snippet carries `origin` (`None`: no
    /// `origin` field, as an older session-manager answers).
    fn hit(session_id: &str, entry_id: &str, origin: Option<Value>) -> Value {
        let mut snippet = json!({"entry_id": entry_id, "role": "user", "text": "…", "ranges": []});
        if let Some(origin) = origin {
            snippet["origin"] = origin;
        }
        json!({"session_id": session_id, "title": "t", "matched_in": "content", "snippet": snippet})
    }

    fn proof(bank: &str) -> Option<Value> {
        Some(json!({ "memory_bank": bank }))
    }

    /// A `session::get-message` reply.
    fn entry(id: &str, role: &str, text: &str, origin: Option<Value>) -> Value {
        json!({"entry": {
            "kind": "message", "id": id, "parent_id": null, "timestamp": 1,
            "origin": origin,
            "message": {"role": role, "content": [{"type": "text", "text": text}]},
        }})
    }

    /// Session-manager over `hits` and entry id → `get-message` reply
    /// (`"timeout"`: the read times out), recording every call.
    struct Fake {
        search: Result<Value, fn() -> Error>,
        entries: Vec<(String, Value)>,
        calls: Mutex<Vec<(String, Value)>>,
    }

    impl Fake {
        fn new(hits: Vec<Value>, entries: &[(&str, Value)]) -> Self {
            Self {
                search: Ok(json!({ "results": hits })),
                entries: entries
                    .iter()
                    .map(|(id, reply)| (id.to_string(), reply.clone()))
                    .collect(),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn failing(error: fn() -> Error) -> Self {
            Self {
                search: Err(error),
                ..Self::new(Vec::new(), &[])
            }
        }

        async fn call(&self, function_id: &'static str, payload: Value) -> Result<Value, Error> {
            self.calls
                .lock()
                .unwrap()
                .push((function_id.to_string(), payload.clone()));
            match function_id {
                "session::search" => self.search.clone().map_err(|error| error()),
                _ => match self
                    .entries
                    .iter()
                    .find(|(id, _)| payload["entry_id"].as_str() == Some(id.as_str()))
                    .map_or(Value::Null, |(_, reply)| reply.clone())
                {
                    reply if reply == "timeout" => Err(Error::Timeout),
                    reply => Ok(reply),
                },
            }
        }

        /// The entry ids read, in call order.
        fn reads(&self) -> Vec<String> {
            let calls = self.calls.lock().unwrap();
            calls
                .iter()
                .filter(|(id, _)| id == "session::get-message")
                .map(|(_, payload)| payload["entry_id"].as_str().unwrap().to_string())
                .collect()
        }
    }

    async fn run(
        fake: &Fake,
        limit: usize,
        own: Option<&str>,
    ) -> Result<(&'static str, Vec<ConversationLine>), MemoryError> {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().to_path_buf()).unwrap();
        search(
            "blog",
            "ferry harbor",
            limit,
            own,
            &store,
            None,
            |id, payload| fake.call(id, payload),
        )
        .await
        .map(|(retrieval, lines, _)| (retrieval, lines))
    }

    fn texts(lines: &[ConversationLine]) -> Vec<&str> {
        lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[tokio::test]
    async fn archived_matches_are_counted_unless_requested() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().to_path_buf()).unwrap();
        for (filter, expected) in [(None, Some(3)), (Some(ArchivedFilter::Only), None)] {
            let (_, _, count) = search(
                "blog",
                "ferry",
                5,
                None,
                &store,
                filter,
                |_, payload| async move {
                    if expected.is_some() {
                        assert_eq!(payload["archived"], "exclude");
                        assert_eq!(payload["count_archived"], true);
                        Ok(json!({"results": [], "archived_matches": 3}))
                    } else {
                        assert_eq!(payload["archived"], "only");
                        assert!(payload.get("count_archived").is_none());
                        Ok(json!({"results": []}))
                    }
                },
            )
            .await
            .unwrap();
            assert_eq!(count, expected);
        }
    }

    // Prevents: a bank created again telling that something from before its deletion matched.
    #[tokio::test]
    async fn a_bank_created_again_says_nothing_of_archived_matches() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().to_path_buf()).unwrap();
        std::fs::create_dir_all(dir.path().join(".trash")).unwrap();
        std::fs::write(dir.path().join(".trash/blog-1000"), "").unwrap();
        assert!(store.deleted_at("blog").unwrap().is_some());
        for matches in [json!(3), Value::Null] {
            let (_, lines, count) = search("blog", "ferry", 5, None, &store, None, |_, _| {
                let matches = matches.clone();
                async move { Ok(json!({"results": [], "archived_matches": matches})) }
            })
            .await
            .unwrap();
            assert_eq!((lines.len(), count), (0, None));
        }
    }

    #[tokio::test]
    async fn the_search_asks_for_the_banks_stamp_and_user_roots() {
        let fake = Fake::new(Vec::new(), &[]);
        assert_eq!(run(&fake, 5, None).await.unwrap(), (SEARCHED, Vec::new()));
        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls[0].0, "session::search");
        assert_eq!(
            calls[0].1,
            json!({"query": "ferry harbor", "limit": 20, "kinds": ["user"], "roots": true,
                   "archived": "exclude", "count_archived": true,
                   "origin": {"memory_bank": "blog"}})
        );
    }

    #[tokio::test]
    async fn an_old_session_manager_reply_is_unavailable_never_its_hits() {
        let said = entry("e1", "user", "the ferry leaves the harbor at 9", None);
        for unproven in [
            hit("s2", "e2", None),
            json!({"session_id": "s2", "title": "ferry harbor", "matched_in": "title"}),
            hit("s2", "e2", Some(Value::Null)),
        ] {
            let fake = Fake::new(
                vec![hit("s1", "e1", proof("blog")), unproven],
                &[("e1", said.clone()), ("e2", said.clone())],
            );
            assert_eq!(run(&fake, 5, None).await.unwrap(), (UNAVAILABLE, vec![]));
            assert!(fake.reads().is_empty(), "nothing is read");
        }
        let fake = Fake::new(Vec::new(), &[]);
        let malformed = Fake {
            search: Ok(json!({ "hits": [] })),
            ..fake
        };
        assert_eq!(
            run(&malformed, 5, None).await.unwrap(),
            (UNAVAILABLE, vec![])
        );
    }

    #[tokio::test]
    async fn hits_proving_another_bank_or_no_valid_proof_are_dropped() {
        let said_at = 1_760_443_200_000_u64;
        let mut six = entry("e6", "user", "ferry harbor six", None);
        six["entry"]["message"]["timestamp"] = json!(said_at);
        let fake = Fake::new(
            vec![
                hit("s1", "e1", proof("other")),
                hit("s2", "e2", Some(json!({}))),
                hit("s3", "e3", Some(json!({ "memory_bank": 7 }))),
                hit("s4", "e4", Some(json!("blog"))),
                hit("s5", "e5", proof("blog-old")),
                hit("s6", "e6", proof("blog")),
            ],
            &[
                ("e1", entry("e1", "user", "ferry harbor one", None)),
                ("e6", six),
            ],
        );
        let (retrieval, lines) = run(&fake, 5, None).await.unwrap();
        assert_eq!(retrieval, SEARCHED);
        assert_eq!(texts(&lines), ["ferry harbor six"]);
        assert_eq!(lines[0].session_id.as_deref(), Some("s6"));
        assert_eq!(lines[0].entry_id.as_deref(), Some("e6"));
        let date = crate::types::local_date(said_at, "%Y-%m-%d %A %H:%M");
        assert_eq!(lines[0].date, date);
        assert_eq!(fake.reads(), ["e6"], "a dropped hit is never read");
    }

    #[tokio::test]
    async fn notices_memory_blocks_and_another_banks_answers_are_dropped() {
        let stamped = |bank: &str| Some(json!({ "turn_id": "t", "memory_bank": bank }));
        let replies = [
            (
                "e1",
                entry("e1", "user", "notified: ferry harbor", stamped("blog")),
            ),
            (
                "e2",
                entry(
                    "e2",
                    "user",
                    "<memory bank=\"blog\">ferry harbor</memory>",
                    None,
                ),
            ),
            (
                "e3",
                entry("e3", "assistant", "ferry harbor", stamped("other")),
            ),
            ("e4", entry("e4", "assistant", "ferry harbor", None)),
            ("e5", entry("e5", "function_result", "ferry harbor", None)),
            ("e6", entry("e6", "user", "   ", None)),
            (
                "e7",
                entry("e7", "user", "which ferry leaves the harbor?", None),
            ),
            (
                "e8",
                entry("e8", "assistant", "the 9:00 ferry", stamped("blog")),
            ),
            ("e9", Value::Null),
        ];
        let hits = (1..=9)
            .map(|i| hit(&format!("s{i}"), &format!("e{i}"), proof("blog")))
            .collect();
        let fake = Fake::new(hits, &replies);
        let (retrieval, lines) = run(&fake, 10, None).await.unwrap();
        assert_eq!(retrieval, SEARCHED);
        assert_eq!(
            texts(&lines),
            ["which ferry leaves the harbor?", "the 9:00 ferry"]
        );
        assert_eq!(lines[0].role, "user");
        assert_eq!(lines[1].role, "assistant");
    }

    #[tokio::test]
    async fn the_callers_own_session_is_skipped_without_spending_a_line() {
        let fake = Fake::new(
            vec![
                hit("s-me", "e1", proof("blog")),
                hit("s-past", "e2", proof("blog")),
                hit("s-older", "e3", proof("blog")),
            ],
            &[
                ("e1", entry("e1", "user", "ferry harbor now", None)),
                ("e2", entry("e2", "user", "ferry harbor before", None)),
                ("e3", entry("e3", "user", "ferry harbor long ago", None)),
            ],
        );
        let (_, lines) = run(&fake, 1, Some("s-me")).await.unwrap();
        assert_eq!(texts(&lines), ["ferry harbor before"]);
        assert!(
            !fake.reads().contains(&"e1".to_string()),
            "{:?}",
            fake.reads()
        );
    }

    #[tokio::test]
    async fn dropped_hits_never_hide_a_later_line() {
        let block = |id: &str| entry(id, "user", "<memory bank=\"blog\">ferry</memory>", None);
        let fake = Fake::new(
            (1..=3)
                .map(|i| hit(&format!("s{i}"), &format!("e{i}"), proof("blog")))
                .collect(),
            &[
                ("e1", block("e1")),
                ("e2", block("e2")),
                ("e3", entry("e3", "user", "ferry harbor three", None)),
            ],
        );
        let (retrieval, lines) = run(&fake, 1, None).await.unwrap();
        assert_eq!(retrieval, SEARCHED);
        assert_eq!(texts(&lines), ["ferry harbor three"]);
    }

    #[tokio::test]
    async fn reads_stop_once_the_limit_is_kept() {
        let ids: Vec<String> = (0..20).map(|i| format!("e{i}")).collect();
        let hits = ids
            .iter()
            .map(|id| hit(&format!("s-{id}"), id, proof("blog")))
            .collect();
        let replies: Vec<(&str, Value)> = ids
            .iter()
            .map(|id| (id.as_str(), entry(id, "user", "ferry harbor", None)))
            .collect();
        let fake = Fake::new(hits, &replies);
        let (_, lines) = run(&fake, 1, None).await.unwrap();
        assert_eq!(lines.len(), 1);
        assert!(fake.reads().len() <= READS, "{:?}", fake.reads());
    }

    #[tokio::test]
    async fn a_failed_read_is_skipped_and_only_failed_reads_are_unavailable() {
        let hits = || {
            (1..=3)
                .map(|i| hit(&format!("s{i}"), &format!("e{i}"), proof("blog")))
                .collect()
        };
        let fake = Fake::new(
            hits(),
            &[
                ("e1", entry("e1", "user", "ferry harbor one", None)),
                ("e2", json!("timeout")),
                ("e3", entry("e3", "user", "ferry harbor three", None)),
            ],
        );
        let (retrieval, lines) = run(&fake, 5, None).await.unwrap();
        assert_eq!(retrieval, SEARCHED);
        assert_eq!(texts(&lines), ["ferry harbor one", "ferry harbor three"]);
        let fake = Fake::new(
            hits(),
            &[("e1", json!("timeout")), ("e2", json!("timeout"))],
        );
        assert_eq!(run(&fake, 5, None).await.unwrap(), (UNAVAILABLE, vec![]));
    }

    #[tokio::test]
    async fn a_failed_search_is_unavailable_and_a_query_it_refuses_is_invalid() {
        for error in [
            (|| Error::Timeout) as fn() -> Error,
            || Error::NotConnected,
            || Error::Remote {
                code: "function_not_found".into(),
                message: "session::search".into(),
                stacktrace: None,
            },
        ] {
            let fake = Fake::failing(error);
            assert_eq!(run(&fake, 5, None).await.unwrap(), (UNAVAILABLE, vec![]));
        }
        let fake = Fake::failing(|| Error::Remote {
            code: "session/invalid_request".into(),
            message: "query is over 16 words".into(),
            stacktrace: None,
        });
        let refused = run(&fake, 5, None).await;
        assert!(
            matches!(refused, Err(MemoryError::InvalidInput(_))),
            "{refused:?}"
        );
    }

    #[tokio::test]
    async fn a_bank_deleted_and_created_again_finds_only_what_followed_the_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().to_path_buf()).unwrap();
        store.ensure_bank("blog", None).await.unwrap();
        store.trash_bank("blog", "main").await.unwrap();
        store.ensure_bank("blog", None).await.unwrap();
        let cut = store.deleted_at("blog").unwrap().unwrap();
        // (entry, the session's `updated_at`, the entry's stored `timestamp`)
        let sessions = [
            ("e-old", Some(cut), Some(cut - 1)),
            ("e-before", Some(cut + 5), Some(cut)),
            ("e-zero", Some(cut + 5), Some(0)),
            ("e-bare", None, None),
            ("e-after", Some(cut + 9), Some(cut + 1)),
        ];
        let fake = || {
            let mut hits = Vec::new();
            let mut replies = Vec::new();
            for (id, updated_at, written) in sessions {
                let mut found = hit(&format!("s-{id}"), id, proof("blog"));
                if let Some(at) = updated_at {
                    found["updated_at"] = json!(at);
                }
                hits.push(found);
                let mut said = entry(id, "user", &format!("ferry harbor {id}"), None);
                said["entry"]["timestamp"] = json!(written);
                // The sender's stamp, late-dated: never the cut's clock.
                said["entry"]["message"]["timestamp"] = json!(cut + 50);
                replies.push((id, said));
            }
            Fake::new(hits, &replies)
        };
        let after = fake();
        let (retrieval, lines, _) =
            search("blog", "ferry harbor", 10, None, &store, None, |id, p| {
                after.call(id, p)
            })
            .await
            .unwrap();
        assert_eq!(retrieval, SEARCHED);
        assert_eq!(texts(&lines), ["ferry harbor e-after"]);
        assert_eq!(after.reads(), ["e-before", "e-zero", "e-bare", "e-after"]);
        assert_eq!(after.calls.lock().unwrap()[0].1["limit"], CUTOFF_HITS);
        // Never deleted: every line, one without a timestamp too, from 20 hits.
        let never = fake();
        let (_, lines) = run(&never, 10, None).await.unwrap();
        assert_eq!(lines.len(), sessions.len());
        assert_eq!(never.calls.lock().unwrap()[0].1["limit"], HITS);
        // An unreadable `.trash` leaves the cut unknown: nothing is searched.
        let blocked = tempfile::tempdir().unwrap();
        let store = Store::open(blocked.path().to_path_buf()).unwrap();
        std::fs::write(blocked.path().join(".trash"), "").unwrap();
        let unknown = fake();
        let found = search("blog", "ferry harbor", 10, None, &store, None, |id, p| {
            unknown.call(id, p)
        })
        .await;
        assert_eq!(found.unwrap(), (UNAVAILABLE, vec![], None));
        assert!(unknown.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn a_token_across_the_window_edge_leaves_no_fragment() {
        let body = "Zq7".repeat(12);
        // Unredacted, the token would sit on characters 997 to 1037.
        let text = format!("ferry {} ghp_{body} and more after it", "a".repeat(990));
        let line = line(
            &entry("e1", "user", &text, None),
            "blog",
            "ferry",
            None,
            "s1".into(),
            "e1".into(),
        )
        .unwrap();
        assert!(!line.text.contains("ghp"), "{}", line.text);
        assert!(!line.text.contains("Zq7"), "{}", line.text);
        assert_eq!(line.text.chars().count(), LINE_CHARS + 1, "{}", line.text);
    }

    #[test]
    fn the_window_is_utf8_safe_and_opens_on_the_longest_query_word() {
        let text = format!(
            "{} The FERRY harbour {}",
            "ção ".repeat(300),
            "ñü ".repeat(400)
        );
        let cut = window(&text, "ferry at");
        assert!(cut.starts_with('…') && cut.ends_with('…'), "{cut}");
        assert_eq!(cut.chars().count(), LINE_CHARS + 2);
        let lead: String = cut.chars().skip(1).take(LEAD_CHARS + 5).collect();
        assert!(lead.ends_with("The FERRY"), "{lead}");
        // Whole up to the limit, on characters, not bytes.
        let short = "ção".repeat(LINE_CHARS / 3);
        assert_eq!(window(&short, "ferry"), short);
    }

    #[test]
    fn a_word_near_the_end_still_gets_a_full_window() {
        let text = format!("{} ferry harbor at nine", "x".repeat(1_100));
        let cut = window(&text, "harbor");
        assert_eq!(cut.chars().count(), LINE_CHARS + 1, "{cut}");
        assert!(
            cut.starts_with('…') && cut.ends_with("harbor at nine"),
            "{cut}"
        );
    }

    #[test]
    fn the_window_opens_at_the_head_when_its_word_was_redacted_away() {
        let body = "Zq7".repeat(12);
        let text = format!(
            "{} the token ghp_{body} {}",
            "early words ".repeat(50),
            "late words ".repeat(100)
        );
        let line = line(
            &entry("e1", "user", &text, None),
            "blog",
            &format!("token ghp_{body}"),
            None,
            "s1".into(),
            "e1".into(),
        )
        .unwrap();
        assert!(line.text.starts_with("early words"), "{}", line.text);
        assert!(line.text.ends_with('…'));
        assert!(!line.text.contains("Zq7"));
    }

    fn deps(dir: &std::path::Path) -> Deps {
        crate::deps::offline_deps(
            dir,
            WorkerConfig {
                embeddings_enabled: false,
                ..WorkerConfig::default()
            },
        )
    }

    /// A turn `t-<id>` of a `kind` session `s-<id>` injected with `bank`.
    fn a_turn(id: &str, kind: &str, bank: &str) {
        crate::hooks::remember_session(&format!("s-{id}"), &json!({ "kind": kind }));
        crate::scope::remember_turn(&format!("t-{id}"), Some(Resolved::named(bank)));
    }

    async fn bank_in(id: &str, deps: &Deps, explicit: Option<&str>) -> Result<String, MemoryError> {
        crate::scope::in_turn(&format!("s-{id}"), &format!("t-{id}"), async {
            search_bank(deps, &Caller::from_baggage(), explicit.map(str::to_string)).await
        })
        .await
    }

    #[tokio::test]
    async fn a_turn_searches_only_its_own_bank_and_only_from_a_users_session() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        a_turn("conv-own", "user", "blog");
        for explicit in [None, Some("blog")] {
            assert_eq!(bank_in("conv-own", &deps, explicit).await.unwrap(), "blog");
        }
        let other = bank_in("conv-own", &deps, Some("main")).await;
        match other {
            Err(MemoryError::Forbidden(message)) => {
                assert!(message.contains("bank `main`"), "{message}")
            }
            other => panic!("expected forbidden, got {other:?}"),
        }
        a_turn("conv-e2e", "e2e", "blog");
        a_turn("conv-auto", "automation", "blog");
        for id in ["conv-e2e", "conv-auto"] {
            let refused = bank_in(id, &deps, None).await;
            assert!(
                matches!(&refused, Err(MemoryError::Forbidden(m)) if m.contains("search past conversations")),
                "{id}: {refused:?}"
            );
        }
        // Outside a turn: the bank named, else the default.
        let none = Caller::default();
        let outside = |bank: Option<&str>| search_bank(&deps, &none, bank.map(str::to_string));
        assert_eq!(outside(Some("notes")).await.unwrap(), "notes");
        assert_eq!(
            outside(None).await.unwrap(),
            deps.config().await.default_bank
        );
    }

    #[tokio::test]
    async fn a_turn_without_a_usable_bank_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        crate::hooks::remember_session("s-conv-none", &json!({ "kind": "user" }));
        crate::scope::remember_turn("t-conv-none", None);
        for explicit in [None, Some("main")] {
            let refused = bank_in("conv-none", &deps, explicit).await;
            assert!(
                matches!(&refused, Err(MemoryError::Forbidden(m)) if m.contains("no memory bank")),
                "{refused:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_bad_query_limit_or_bank_is_invalid_and_an_unknown_bank_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        let ask = |query: &str, bank: Option<&str>, limit: Option<u32>| ConversationsRequest {
            archived: None,
            query: query.into(),
            session_id: None,
            entry_id: None,
            bank: bank.map(str::to_string),
            limit,
        };
        for req in [
            ask("  ", Some("blog"), None),
            ask("ferry", Some("blog"), Some(0)),
            ask("ferry", Some("blog"), Some(11)),
            ask("ferry", Some("My Blog"), None),
        ] {
            let refused = conversations(&deps, req).await;
            assert!(
                matches!(refused, Err(MemoryError::InvalidInput(_))),
                "{refused:?}"
            );
        }
        let unknown = conversations(&deps, ask("ferry", Some("blog"), Some(10))).await;
        assert!(
            matches!(unknown, Err(MemoryError::BankNotFound(_))),
            "{unknown:?}"
        );
    }

    #[tokio::test]
    async fn a_turn_searches_its_own_bank_before_anything_created_it() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        a_turn("conv-new", "user", "w-abc");
        let req = ConversationsRequest {
            archived: None,
            query: "ferry harbor".into(),
            session_id: None,
            entry_id: None,
            bank: None,
            limit: None,
        };
        let reply = crate::scope::in_turn("s-conv-new", "t-conv-new", conversations(&deps, req))
            .await
            .unwrap();
        assert_eq!(reply.bank, "w-abc");
        // Offline, session-manager does not answer.
        assert_eq!(reply.retrieval, UNAVAILABLE);
    }

    /// A `session::messages` item said at `ts`.
    fn item(id: &str, role: &str, text: &str, origin: Option<Value>) -> Value {
        json!({"entry_id": id, "origin": origin, "message": {
            "role": role, "content": [{"type": "text", "text": text}], "timestamp": 1_760_443_200_000_i64,
        }})
    }

    #[test]
    fn reading_around_a_line_keeps_only_the_banks_messages_in_order() {
        let other = || Some(json!({ "memory_bank": "main" }));
        let secret = format!("{} ghp_{}", "a".repeat(490), "Zq7".repeat(12));
        let items = [
            item("u1", "user", "asked in another bank", None),
            item("a1", "assistant", "answered in another bank", other()),
            item("u2", "user", "when does the ferry leave?", None),
            // A step with no text still says whose turn it is.
            item("a2", "assistant", "", proof("blog")),
            item("a3", "assistant", "a reply of another bank", other()),
            item("u3", "user", "and from where?", None),
            item("a4", "assistant", "from the pier", proof("blog")),
            item("n1", "user", "a notice", proof("blog")),
            item("m1", "user", "<memory bank=\"blog\">told</memory>", None),
            // Cut before redaction, the token would leave its head.
            item("u4", "user", &secret, None),
            item("a5", "assistant", "noted", proof("blog")),
            item("a6", "assistant", "before memory was installed", None),
            item("u5", "user", "nobody answered this", None),
        ];
        let lines = nearby(&items, 2, "blog");
        let said: Vec<_> = lines
            .iter()
            .map(|l| (l.role.as_str(), l.text.as_str()))
            .collect();
        assert_eq!(said.len(), 5, "{said:?}");
        assert_eq!(said[0], ("user", "when does the ferry leave?"));
        assert_eq!(said[1], ("user", "and from where?"));
        assert_eq!(said[2], ("assistant", "from the pier"));
        assert!(said[3].1.starts_with("aaa") && !said[3].1.contains("ghp"));
        assert_eq!(said[4], ("assistant", "noted"));
        for line in &lines {
            assert!(line.date.starts_with("2025-10-1"), "{}", line.date);
            assert!(line.session_id.is_none() && line.entry_id.is_none());
        }
        assert!(nearby(&items, 2, "notes").is_empty(), "another bank's line");
    }

    #[test]
    fn a_search_says_what_to_do_next_unless_it_did_not_run() {
        let lines = [spoken(None, "user".into(), 1, "ferry".into())];
        assert_eq!(hint(SEARCHED, &lines, true), Some(HINT));
        assert_eq!(hint(SEARCHED, &lines, false), None, "nothing to read there");
        assert_eq!(hint(SEARCHED, &[], true), Some(EMPTY_HINT));
        assert_eq!(hint(UNAVAILABLE, &[], true), None);
    }

    #[test]
    fn a_long_conversation_keeps_every_user_message_then_the_nearest_replies() {
        let long = "word ".repeat(400);
        let mut items = vec![item("u0", "user", "the first thing said", None)];
        for n in 0..60 {
            items.push(item(
                &format!("a{n}"),
                "assistant",
                &format!("{n}# {long}"),
                proof("blog"),
            ));
        }
        items.push(item("u1", "user", "the last thing said", None));
        items.push(item("end", "assistant", "bye", proof("blog")));
        let lines = nearby(&items, 30, "blog");
        // As the agent gets it: short lines count for their role and date too.
        let sent =
            |lines: &[ConversationLine]| serde_json::to_string(lines).unwrap().chars().count();
        let chars = sent(&lines);
        assert!(
            chars <= AROUND_CHARS + 100 && chars > AROUND_CHARS - 700,
            "{chars}"
        );
        for text in ["ok".to_string(), "\"\n".repeat(300)] {
            let items: Vec<_> = (0..2_000)
                .map(|n| item(&format!("s{n}"), "assistant", &text, proof("blog")))
                .collect();
            let chars = sent(&nearby(&items, 0, "blog"));
            assert!(chars <= AROUND_CHARS + 200, "{chars}");
        }
        assert_eq!(lines[0].text, "the first thing said");
        assert_eq!(lines.last().unwrap().text, "the last thing said");
        // items[30] is reply 29.
        assert!(
            lines.iter().any(|l| l.text.starts_with("29# ")),
            "{lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|l| l.text.starts_with("0# ") || l.text == "bye")
        );
        let cut = &lines[1].text;
        assert!(
            cut.ends_with('…') && cut.chars().count() == AROUND_LINE_CHARS + 1,
            "{cut}"
        );
        // The line itself stays when the user's own words fill the room.
        let mut items: Vec<_> = (0..40)
            .map(|n| item(&format!("u{n}"), "user", &long, None))
            .collect();
        items.push(item("the-line", "assistant", "the line", proof("blog")));
        let lines = nearby(&items, 40, "blog");
        assert_eq!(lines.last().unwrap().text, "the line");
    }

    #[tokio::test]
    async fn only_a_past_conversation_of_the_users_own_can_be_read_around() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path());
        a_turn("conv-around", "user", "blog");
        for (meta, yes) in [
            (
                json!({ "kind": "user", "metadata": { "fs_scope": {} } }),
                true,
            ),
            (json!({}), true),
            (json!({ "kind": "e2e" }), false),
            (json!({ "kind": "automation" }), false),
            (json!({ "metadata": { "spawned_by": "s" } }), false),
            (
                json!({ "forked_from": "c", "metadata": { "spawned_by": "s" } }),
                false,
            ),
        ] {
            assert_eq!(covered(&meta), yes, "{meta}");
        }
        let read = |session_id: Option<&str>, entry_id: Option<&str>, bank: Option<&str>| {
            let req = ConversationsRequest {
                archived: None,
                query: String::new(),
                session_id: session_id.map(str::to_string),
                entry_id: entry_id.map(str::to_string),
                bank: bank.map(str::to_string),
                limit: None,
            };
            crate::scope::in_turn("s-conv-around", "t-conv-around", conversations(&deps, req))
        };
        let own = read(Some("s-conv-around"), Some("e1"), None).await;
        assert!(
            matches!(&own, Err(MemoryError::InvalidInput(m)) if m.contains("a line this function returned")),
            "{own:?}"
        );
        // An empty id is an absent one: with both, a search, here of nothing.
        for (session_id, entry_id) in [
            (Some("s-conv-past"), None),
            (None, Some("e1")),
            (Some("s-conv-past"), Some("")),
            (Some(""), Some("")),
        ] {
            let refused = read(session_id, entry_id, None).await;
            assert!(
                matches!(refused, Err(MemoryError::InvalidInput(_))),
                "{refused:?}"
            );
        }
        let other_bank = read(Some("s-conv-past"), Some("e1"), Some("main")).await;
        assert!(
            matches!(other_bank, Err(MemoryError::Forbidden(_))),
            "{other_bank:?}"
        );
        // Offline, session-manager does not answer: no lines, and no hint.
        let reply = read(Some("s-conv-past"), Some("e1"), None).await.unwrap();
        assert_eq!(
            (reply.retrieval.as_str(), reply.lines.len()),
            (UNAVAILABLE, 0)
        );
        assert!(reply.hint.is_none());
    }
}
