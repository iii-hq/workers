//! `memory::conversations`: a bank's past conversations, searched for what
//! was said. One `session::search` filtered on the bank the hook stamped on
//! each turn, whose hits must carry the server's proof of that filter, then
//! one `session::get-message` per kept hit. Each line is redacted whole
//! before it is cut, so a secret never leaves half-visible.

use std::future::Future;
use std::time::Duration;

use futures_util::{StreamExt, stream};
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{parse_entry, session_code, session_page};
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

pub const SEARCHED: &str = "session-search";
pub const UNAVAILABLE: &str = "session-search-unavailable";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConversationsRequest {
    /// 2 to 5 distinctive words, each matched (as a word's start or a
    /// typo away) somewhere in a session's messages of the bank; its line
    /// is the session's best message, which may hold only some of them.
    pub query: String,
    /// Bank whose conversations are searched; omitted: the calling turn's
    /// bank, else the configured default. From a turn, only its own bank.
    #[serde(default)]
    pub bank: Option<String>,
    /// Lines returned, 1 to 10 (default 5).
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConversationsResponse {
    pub bank: String,
    /// `session-search`: the search ran, and no lines means no match.
    /// `session-search-unavailable`: session-manager did not answer in
    /// time, or cannot filter by bank; no lines then says nothing.
    pub retrieval: String,
    pub lines: Vec<ConversationLine>,
}

/// One message quoted from a past conversation: not a memory.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ConversationLine {
    pub session_id: String,
    pub entry_id: String,
    /// `user` or `assistant`.
    pub role: String,
    /// The message's text, redacted; past 1,000 characters, a window of
    /// 1,000 around the query's longest word, with `…` where it was cut.
    pub text: String,
}

pub async fn conversations(
    deps: &Deps,
    req: ConversationsRequest,
) -> Result<ConversationsResponse, MemoryError> {
    let query = req.query.trim();
    if query.is_empty() {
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
    let call = |function_id: &'static str, payload: Value| {
        session_page(&deps.iii, function_id, payload, TOTAL_MS)
    };
    let own = caller.session_id.as_deref();
    let store = deps.store().await;
    let found = tokio::time::timeout(
        Duration::from_millis(TOTAL_MS),
        search(&bank, query, limit as usize, own, &store, call),
    )
    .await;
    let (retrieval, lines) = found.unwrap_or(Ok((UNAVAILABLE, Vec::new())))?;
    Ok(ConversationsResponse {
        bank,
        retrieval: retrieval.into(),
        lines,
    })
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
    call: C,
) -> Result<(&'static str, Vec<ConversationLine>), MemoryError>
where
    C: Fn(&'static str, Value) -> F,
    F: Future<Output = Result<Value, Error>>,
{
    let unavailable = Ok((UNAVAILABLE, Vec::new()));
    // Sessions keep a deleted bank's stamp: a bank created again under its
    // name must not read them, so an unknown cut searches nothing.
    let cutoff = match store.deleted_at(bank) {
        Ok(cutoff) => cutoff,
        Err(e) => {
            tracing::warn!(bank, error = %e, "unreadable .trash: conversations not searched");
            return unavailable;
        }
    };
    let reply = call(
        "session::search",
        json!({
            "query": query, "limit": if cutoff.is_some() { CUTOFF_HITS } else { HITS },
            "kinds": ["user"], "roots": true,
            "origin": { "memory_bank": bank },
        }),
    )
    .await;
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
    Ok((SEARCHED, lines))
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
    let (_, role, text, _) = parse_entry(&item)?;
    let stamped = entry.pointer("/origin/memory_bank").and_then(Value::as_str) == Some(bank);
    if !(role == "user" || (role == "assistant" && stamped)) {
        return None;
    }
    let text = text.trim();
    if text.is_empty() || text.starts_with("<memory ") {
        return None;
    }
    Some(ConversationLine {
        session_id,
        entry_id,
        role,
        text: window(&crate::redact::redact(text).text, query),
    })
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
        search("blog", "ferry harbor", limit, own, &store, |id, payload| {
            fake.call(id, payload)
        })
        .await
    }

    fn texts(lines: &[ConversationLine]) -> Vec<&str> {
        lines.iter().map(|l| l.text.as_str()).collect()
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
                ("e6", entry("e6", "user", "ferry harbor six", None)),
            ],
        );
        let (retrieval, lines) = run(&fake, 5, None).await.unwrap();
        assert_eq!(retrieval, SEARCHED);
        assert_eq!(texts(&lines), ["ferry harbor six"]);
        assert_eq!(lines[0].session_id, "s6");
        assert_eq!(lines[0].entry_id, "e6");
        assert_eq!(fake.reads(), ["e6"], "a dropped hit is never read");
    }

    #[tokio::test]
    async fn notices_memory_blocks_and_another_banks_answers_are_dropped() {
        let stamped = |bank: &str| Some(json!({ "turn_id": "t", "memory_bank": bank }));
        let replies = [
            (
                "e1",
                entry("e1", "user", "woken: ferry harbor", stamped("blog")),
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
        let (retrieval, lines) = search("blog", "ferry harbor", 10, None, &store, |id, p| {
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
        let found = search("blog", "ferry harbor", 10, None, &store, |id, p| {
            unknown.call(id, p)
        })
        .await;
        assert_eq!(found.unwrap(), (UNAVAILABLE, vec![]));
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
            query: query.into(),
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
            query: "ferry harbor".into(),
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
}
