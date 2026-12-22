//! The titles of the conversations memories came from: a memory keeps its
//! session's id, and session-manager holds the title (`session::get`), one
//! read per conversation, kept for a minute.
//!
//! A title is a person's own words: it goes only to a caller outside a turn,
//! and into no log or trace of this worker's ([`crate::traces`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use futures_util::{StreamExt, stream};
use iii_sdk::IIIClient;
use serde_json::Value;

use crate::types::now_ms;

/// How long a title is believed.
const FRESH_MS: u64 = 60_000;
/// Conversations read at a time, and in one call.
const AT_A_TIME: usize = 8;
const PER_CALL: usize = 200;
/// What a call waits for all of them; those missing by then have no title.
const PATIENCE: Duration = Duration::from_secs(4);
const CACHED: usize = 4_096;

type Cache = HashMap<String, (Option<String>, u64)>;

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn cached(session: &str, now: u64) -> Option<Option<String>> {
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .get(session)
        .filter(|(_, read)| now.saturating_sub(*read) < FRESH_MS)
        .map(|(title, _)| title.clone())
}

fn keep(session: &str, title: Option<String>, now: u64) {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= CACHED {
        cache.retain(|_, (_, read)| now.saturating_sub(*read) < FRESH_MS);
    }
    if cache.len() < CACHED {
        cache.insert(session.to_string(), (title, now));
    }
}

/// The `title` of a session's `meta`; `None` for an untitled one.
fn title_of(meta: &Value) -> Option<String> {
    let title = meta.get("title")?.as_str()?.trim();
    (!title.is_empty()).then(|| title.to_string())
}

/// One conversation's title: `None` when it has none, was deleted, or
/// session-manager did not answer.
pub(crate) async fn title(iii: &IIIClient, session: &str) -> Option<String> {
    if let Some(known) = cached(session, now_ms()) {
        return known;
    }
    let title = match crate::scope::session_meta(iii, session.to_string()).await {
        Ok(meta) => meta.as_ref().and_then(title_of),
        // Not an answer: asked again next time.
        Err(_) => return None,
    };
    keep(session, title.clone(), now_ms());
    title
}

/// The titles of `sessions`, by session id; one with none is left out.
pub(crate) async fn titles<'a>(
    iii: &IIIClient,
    sessions: impl Iterator<Item = &'a str>,
) -> BTreeMap<String, String> {
    let mut seen = HashSet::new();
    let sessions: Vec<String> = sessions
        .filter(|session| seen.insert(*session))
        .take(PER_CALL)
        .map(str::to_string)
        .collect();
    let mut found = BTreeMap::new();
    let read = async {
        let mut reads = stream::iter(sessions)
            .map(|session| async move {
                let title = title(iii, &session).await;
                (session, title)
            })
            .buffer_unordered(AT_A_TIME);
        while let Some((session, title)) = reads.next().await {
            if let Some(title) = title {
                found.insert(session, title);
            }
        }
    };
    // What was read in time stays in `found`.
    let _ = tokio::time::timeout(PATIENCE, read).await;
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_blank_title_is_none() {
        assert_eq!(
            title_of(&json!({"title": " Release 2.4 "})).as_deref(),
            Some("Release 2.4")
        );
        for meta in [
            json!({}),
            json!({"title": "  "}),
            json!({"title": 4}),
            json!(null),
        ] {
            assert_eq!(title_of(&meta), None, "{meta}");
        }
    }

    #[test]
    fn a_title_is_believed_for_a_minute() {
        keep("titles-test", Some("Release 2.4".into()), 1_000);
        let at = |now| cached("titles-test", now);
        assert_eq!(at(60_999), Some(Some("Release 2.4".into())));
        assert_eq!(at(61_000), None);
        assert_eq!(cached("titles-test-unknown", 1_000), None);
    }
}
