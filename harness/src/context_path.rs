//! The turn's context read: the active path from the latest `compaction`
//! record (or from the kept tail it names, when that starts before it)
//! instead of every page of the chat, using `session::messages { start_at }`.
//!
//! A step reads more than the window it sends, so the read keeps whatever
//! the step looks at before the window start, and reads the whole path when
//! it cannot prove the slice gives the step what the whole path would:
//!
//! - `compaction_anchor` opens the window at the record (`tail_start_entry_id`
//!   null) or at its kept tail (a string): the slice starts there, so the
//!   latest record, the boundary and `record_index` resolve the same way. A
//!   record without a summary, a boundary that is missing, not a string or
//!   not on the path all open the window at the root: the whole path (an
//!   off-path boundary's read already starts at the root, with no error).
//!   A record appended while the read runs is held to the same test, since
//!   the window opens from the latest one;
//! - the session's first `runtime_context` entry (the frozen system-prompt
//!   aid) is fetched on its own and put first when the slice lacks it. The
//!   lookup reads the path that ends at the slice's last entry, so a branch
//!   switch since cannot pair the slice with another branch's aid. A last
//!   entry deleted since, a failed lookup, or an answer without
//!   `start_offset` (a session-manager without `start_at` swapped in since
//!   the probe) reads the whole path;
//! - a `message_order` moves only messages logged before it
//!   (`crate::window::build`), so one before the slice never reaches into it;
//! - a `message_order` in the slice naming an entry outside it (it could move
//!   a message across the window start), the previous step's watermark
//!   outside it (the window moves what arrived after it), or, with no
//!   watermark, a reply or notice this step already wrote outside it: the
//!   whole path;
//! - an older session-manager ignores `start_at` and answers no
//!   `start_offset`: its pages are the whole path from the root;
//! - a branch switch while the read follows its pages makes the next page's
//!   cursor stale: the read starts over and reads the whole path.
//!
//! The probe for the record asks for a full page, so a chat never compacted
//! is read in as many calls as a plain read; a kept tail is read up to the
//! record and joined to the probe's page.
//!
//! A `harness::todo` result before the slice is not in it: the caller checks
//! the log for one only when it would tell the list back
//! ([`crate::clients::SessionClient::path_holds_successful_result`], on the
//! path that ends at the read's last entry). Memory's recall looks at delivered
//! messages of any age: a step that calls it reads those besides, without the
//! replies and tool output between them
//! ([`crate::clients::SessionClient::delivered_messages`]).

use std::collections::{BTreeSet, HashSet};
use std::future::Future;

use serde_json::{Value, json};

use crate::clients::session::LoadedEntry;
use crate::error::HarnessError;
use crate::window::{MESSAGE_ORDER, RUNTIME_CONTEXT};

/// The custom type of the record the window opens from.
pub(crate) const COMPACTION: &str = "compaction";
const MESSAGES: &str = "session::messages";
const PAGE_LIMIT: u64 = 500;
/// The error code session-manager answers for a cursor whose entry left
/// the path.
const INVALID_CURSOR: &str = "session/invalid_cursor";

fn is_code(error: &HarnessError, code: &str) -> bool {
    matches!(error, HarnessError::Dependency(message) if message.contains(code))
}

/// Where the read calls session-manager ([`crate::clients::SessionClient`]).
pub(crate) trait PathSource {
    fn call(
        &self,
        function_id: &str,
        payload: Value,
    ) -> impl Future<Output = Result<Value, HarnessError>> + Send;
}

/// What the step looks at outside its window.
pub(crate) struct StepView<'a> {
    /// The previous step's watermark (`TurnRecord::watermark_entry_id`).
    pub prev_watermark: Option<&'a str>,
    /// Entries this step writes (its reply, its first notice): an earlier
    /// attempt may have left them before a record written since.
    pub own_entries: &'a [&'a str],
}

#[derive(Debug)]
pub(crate) struct ContextPath {
    pub entries: Vec<LoadedEntry>,
    /// The read opened after the root (see the module docs).
    pub partial: bool,
}

enum Read {
    Whole(Vec<LoadedEntry>),
    Slice(Vec<LoadedEntry>),
    /// The whole path is needed and not read yet.
    Fallback,
}

/// The entries the turn's step builds its context from: every one it would
/// read on the whole active path, oldest first.
pub(crate) async fn read<S: PathSource + Sync>(
    source: &S,
    session_id: &str,
    step: &StepView<'_>,
) -> Result<ContextPath, HarnessError> {
    match from_slice(source, session_id, step).await {
        Ok(Some(context)) => Ok(context),
        Ok(None) => whole(source, session_id).await,
        // A branch switch moved the path the read was following.
        Err(e) if is_code(&e, INVALID_CURSOR) => {
            tracing::debug!(session_id, "context read restarted after a branch switch");
            whole(source, session_id).await
        }
        Err(e) => Err(e),
    }
}

/// The read from the latest record; `None` when the step needs the whole
/// path.
async fn from_slice<S: PathSource + Sync>(
    source: &S,
    session_id: &str,
    step: &StepView<'_>,
) -> Result<Option<ContextPath>, HarnessError> {
    let slice = match from_compaction(source, session_id).await? {
        Read::Whole(entries) => {
            return Ok(Some(ContextPath {
                entries,
                partial: false,
            }));
        }
        Read::Slice(entries) => entries,
        Read::Fallback => return Ok(None),
    };
    let Some(mut slice) = complete(source, session_id, step, slice).await? else {
        return Ok(None);
    };
    let Some(last) = slice.last().map(|e| e.entry_id.clone()) else {
        return Ok(None);
    };
    match first_runtime_context(source, session_id, &last).await {
        Ok(Some(Some(first))) if !slice.iter().any(|e| e.entry_id == first.entry_id) => {
            slice.insert(0, first);
        }
        Ok(Some(_)) => {}
        // The whole path holds the aid: read it rather than guess, when the
        // answer is unverified, the last entry is gone or the lookup failed.
        Ok(None) => return Ok(None),
        Err(e) => {
            tracing::debug!(session_id, error = %e, "runtime_context lookup failed; reading the whole path");
            return Ok(None);
        }
    }
    tracing::debug!(
        session_id,
        entries = slice.len(),
        "context read from the latest compaction record"
    );
    Ok(Some(ContextPath {
        entries: slice,
        partial: true,
    }))
}

async fn whole<S: PathSource + Sync>(
    source: &S,
    session_id: &str,
) -> Result<ContextPath, HarnessError> {
    let mut entries = Vec::new();
    let first = source
        .call(MESSAGES, page_payload(session_id, None))
        .await?;
    push_page(session_id, &first, &mut entries);
    rest(source, session_id, &first, &mut entries).await?;
    Ok(ContextPath {
        entries,
        partial: false,
    })
}

/// The path from the latest record, or from its kept tail.
async fn from_compaction<S: PathSource + Sync>(
    source: &S,
    session_id: &str,
) -> Result<Read, HarnessError> {
    // A full page from the record: a chat with none gets its first page
    // from the root, which is the plain read's first page.
    let mut payload = page_payload(session_id, None);
    payload["start_at"] = json!({ "latest_custom_type": COMPACTION });
    let first = source.call(MESSAGES, payload).await?;
    let mut entries = Vec::new();
    push_page(session_id, &first, &mut entries);
    if first
        .get("start_offset")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        == 0
    {
        // An older session-manager, a chat never compacted, or a record at
        // the root: the whole path's first page.
        rest(source, session_id, &first, &mut entries).await?;
        return Ok(Read::Whole(entries));
    }
    let Some((record_id, data)) = entries.first().and_then(|entry| {
        let custom = entry
            .custom
            .as_ref()
            .filter(|c| c.custom_type == COMPACTION)?;
        Some((entry.entry_id.clone(), custom.data.clone()))
    }) else {
        return Ok(Read::Fallback);
    };
    if data.get("summary").and_then(Value::as_str).is_none() {
        return Ok(Read::Fallback);
    }
    match data.get("tail_start_entry_id") {
        Some(Value::Null) => {}
        Some(Value::String(tail)) => {
            let Some((mut head, from_root)) =
                head_before(source, session_id, tail, &record_id).await?
            else {
                return Ok(Read::Fallback);
            };
            head.append(&mut entries);
            entries = head;
            rest(source, session_id, &first, &mut entries).await?;
            if from_root {
                return Ok(Read::Whole(entries));
            }
            return Ok(checked(entries));
        }
        _ => return Ok(Read::Fallback),
    }
    rest(source, session_id, &first, &mut entries).await?;
    Ok(checked(entries))
}

/// The entries from the kept tail `tail` up to the record (left out: the
/// probe's page starts there), and whether the read began at the root
/// instead: session-manager opens a tail off the path there, and that
/// read is the whole path the window falls back to. `None` when the record
/// does not follow the tail.
async fn head_before<S: PathSource + Sync>(
    source: &S,
    session_id: &str,
    tail: &str,
    record_id: &str,
) -> Result<Option<(Vec<LoadedEntry>, bool)>, HarnessError> {
    let mut payload = page_payload(session_id, None);
    payload["start_at"] = json!({ "entry_id": tail });
    // Never an error for a tail off the path (a failed call errors the
    // turn's trace even when it recovers).
    let Ok(mut page) = source.call(MESSAGES, payload).await else {
        return Ok(None);
    };
    let mut head = Vec::new();
    push_page(session_id, &page, &mut head);
    let from_root = head.first().is_none_or(|first| first.entry_id != tail);
    let mut seen = BTreeSet::new();
    loop {
        if let Some(at) = head.iter().position(|e| e.entry_id == record_id) {
            head.truncate(at);
            return Ok(Some((head, from_root)));
        }
        let Some(cursor) = next_cursor(&page).map(str::to_string) else {
            return Ok(None);
        };
        if !seen.insert(cursor.clone()) {
            return Err(HarnessError::Dependency(format!(
                "session::messages repeated cursor while loading {session_id}"
            )));
        }
        page = source
            .call(MESSAGES, page_payload(session_id, Some(&cursor)))
            .await?;
        push_page(session_id, &page, &mut head);
    }
}

/// A record appended while this read ran sits later in the slice, and the
/// window opens from it: it has to open inside the slice too.
fn checked(entries: Vec<LoadedEntry>) -> Read {
    if latest_record_opens_inside(&entries) {
        Read::Slice(entries)
    } else {
        Read::Fallback
    }
}

/// Whether the latest `compaction` record in `entries` opens the window
/// among them, as `compaction_anchor` reads it: it has a summary, and its
/// boundary is null (the record) or the id of one of them.
fn latest_record_opens_inside(entries: &[LoadedEntry]) -> bool {
    let Some(data) = entries
        .iter()
        .rev()
        .filter_map(|e| e.custom.as_ref())
        .find(|c| c.custom_type == COMPACTION)
        .map(|c| &c.data)
    else {
        return true;
    };
    data.get("summary").and_then(Value::as_str).is_some()
        && match data.get("tail_start_entry_id") {
            Some(Value::Null) => true,
            Some(Value::String(tail)) => entries.iter().any(|e| e.entry_id == *tail),
            _ => false,
        }
}

/// `slice` when the step sees in it everything it would on the whole path
/// (see the module docs), else `None`.
async fn complete<S: PathSource + Sync>(
    source: &S,
    session_id: &str,
    step: &StepView<'_>,
    slice: Vec<LoadedEntry>,
) -> Result<Option<Vec<LoadedEntry>>, HarnessError> {
    let ids: HashSet<&str> = slice.iter().map(|e| e.entry_id.as_str()).collect();
    let orders_inside = slice
        .iter()
        .filter_map(|e| e.custom.as_ref())
        .filter(|c| c.custom_type == MESSAGE_ORDER)
        .all(|c| {
            let after = c.data.get("after").and_then(Value::as_str);
            let moved = c.data.get("moved").and_then(Value::as_array);
            after.is_none_or(|id| ids.contains(id))
                && moved.is_none_or(|moved| {
                    moved
                        .iter()
                        .filter_map(Value::as_str)
                        .all(|id| ids.contains(id))
                })
        });
    if !orders_inside {
        return Ok(None);
    }
    match step.prev_watermark {
        Some(watermark) if !ids.contains(watermark) => return Ok(None),
        Some(_) => {}
        None => {
            for own in step.own_entries.iter().filter(|id| !ids.contains(**id)) {
                let probe = json!({ "session_id": session_id, "entry_id": own,
                    "include_image_data": false });
                let found = source.call("session::get-message", probe).await?;
                if found.get("entry").is_some_and(|entry| !entry.is_null()) {
                    return Ok(None);
                }
            }
        }
    }
    Ok(Some(slice))
}

/// The first `runtime_context` entry on the path that ends at `last`:
/// `Some(None)` when it has none, `None` when the answer does not show the
/// lookup was placed (no `start_offset`: a session-manager without
/// `start_at` answers from the root, which may hold a message first).
async fn first_runtime_context<S: PathSource + Sync>(
    source: &S,
    session_id: &str,
    last: &str,
) -> Result<Option<Option<LoadedEntry>>, HarnessError> {
    let mut payload = page_payload(session_id, None);
    payload["from_entry_id"] = json!(last);
    payload["limit"] = json!(1);
    payload["custom_types"] = json!([RUNTIME_CONTEXT]);
    payload["start_at"] = json!({ "first_custom_type": RUNTIME_CONTEXT });
    let page = source.call(MESSAGES, payload).await?;
    if page.get("start_offset").and_then(Value::as_u64).is_none() {
        return Ok(None);
    }
    let mut entries = Vec::new();
    push_page(session_id, &page, &mut entries);
    // None on the path: the read started at the root's first entry.
    Ok(Some(entries.into_iter().next().filter(|e| {
        e.custom
            .as_ref()
            .is_some_and(|c| c.custom_type == RUNTIME_CONTEXT)
    })))
}

fn page_payload(session_id: &str, cursor: Option<&str>) -> Value {
    let mut payload = json!({
        "session_id": session_id,
        "include_custom": true,
        "limit": PAGE_LIMIT,
    });
    if let Some(cursor) = cursor {
        payload["cursor"] = json!(cursor);
    }
    payload
}

fn push_page(session_id: &str, page: &Value, out: &mut Vec<LoadedEntry>) {
    for item in page
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match serde_json::from_value::<LoadedEntry>(item.clone()) {
            Ok(entry) => out.push(entry),
            Err(e) => {
                tracing::warn!(session_id, error = %e, "skipping unparseable session entry")
            }
        }
    }
}

fn next_cursor(page: &Value) -> Option<&str> {
    page.get("next_cursor")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty())
}

/// Every page after `page`, following its cursor.
async fn rest<S: PathSource + Sync>(
    source: &S,
    session_id: &str,
    page: &Value,
    out: &mut Vec<LoadedEntry>,
) -> Result<(), HarnessError> {
    let mut seen = BTreeSet::new();
    let mut cursor = next_cursor(page).map(str::to_string);
    while let Some(current) = cursor {
        if !seen.insert(current.clone()) {
            return Err(HarnessError::Dependency(format!(
                "session::messages repeated cursor while loading {session_id}"
            )));
        }
        let page = source
            .call(MESSAGES, page_payload(session_id, Some(&current)))
            .await?;
        push_page(session_id, &page, out);
        cursor = next_cursor(&page).map(str::to_string);
    }
    Ok(())
}

#[cfg(test)]
#[path = "context_path_tests.rs"]
mod tests;
