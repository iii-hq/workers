//! Calls approval-gate holds for a person's decision, read with
//! `approval::list-pending`. The console distinguishes a missing gate from
//! a failed read. Status and timeout checks keep their best-effort reads.

use std::collections::BTreeMap;
use std::future::Future;

use iii_sdk::{IIIClient, errors::Error};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const LIST_PENDING_FN: &str = "approval::list-pending";
const PAGE_LIMIT: u64 = 500;
const MAX_PAGES: usize = 20;

/// A call held by approval-gate. `session_id` and `function_call_id` name the
/// hold for `approval::resolve`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PendingCall {
    /// The session of the held turn: the node's, or a direct sub-agent's.
    pub session_id: String,
    pub function_call_id: String,
    pub function_id: String,
    /// Epoch ms the call was held.
    pub pending_at: i64,
}

/// Held calls keyed by session id.
pub type Holds = BTreeMap<String, Vec<PendingCall>>;

/// Files each `approval::list-pending` record under its own session and under
/// its session's parent. A record missing one of [`PendingCall`]'s fields is
/// skipped. Pure.
// shortcut: direct sub-agents only (holds carry no root session); walk harness::session-tree if deeper nesting is needed
pub fn index(rows: &[Value]) -> Holds {
    let mut holds = Holds::new();
    for row in rows {
        let Ok(call) = PendingCall::deserialize(row) else {
            continue;
        };
        let parent = row["session_metadata"]["parent_session_id"].as_str();
        if let Some(parent) = parent.filter(|p| *p != call.session_id) {
            holds
                .entry(parent.to_string())
                .or_default()
                .push(call.clone());
        }
        holds.entry(call.session_id.clone()).or_default().push(call);
    }
    holds
}

/// Every pending hold, or `None` when `approval::list-pending` fails (not
/// registered, refused, timed out, or an unexpected reply).
pub async fn fetch(iii: &IIIClient, timeout_ms: u64) -> Option<Holds> {
    Some(index(&read(iii, timeout_ms, json!({})).await.ok()?))
}

/// An engine without approval-gate holds nothing. A failed check is unknown.
pub(crate) async fn fetch_for_list(iii: &IIIClient, timeout_ms: u64) -> Option<Holds> {
    match read(iii, timeout_ms, json!({})).await {
        Ok(rows) => Some(index(&rows)),
        Err(ReadError::Absent) => Some(Holds::new()),
        Err(ReadError::Failed) => None,
    }
}

/// The earliest `pending_at` of a call held on `session_id` or a direct
/// sub-agent of it, read filtered to that session; `None` when none is held or
/// a read fails.
pub async fn held_from(iii: &IIIClient, timeout_ms: u64, session_id: &str) -> Option<i64> {
    // Two reads: list-pending's filters are ANDed, and a sub-agent's hold is
    // found by its `parent_session_id`.
    let mut rows = read(iii, timeout_ms, json!({ "session_id": session_id }))
        .await
        .ok()?;
    let parent = json!({ "metadata": { "parent_session_id": session_id } });
    rows.extend(read(iii, timeout_ms, parent).await.ok()?);
    earliest(&index(&rows), session_id)
}

/// The earliest `pending_at` of the calls `holds` files under `session_id`. Pure.
pub fn earliest(holds: &Holds, session_id: &str) -> Option<i64> {
    holds.get(session_id)?.iter().map(|p| p.pending_at).min()
}

#[derive(Debug, PartialEq)]
enum ReadError {
    Absent,
    Failed,
}

async fn read(iii: &IIIClient, timeout_ms: u64, filter: Value) -> Result<Vec<Value>, ReadError> {
    read_pages(filter, |payload| {
        iii.call(iii_sdk::CallRequest {
            function_id: LIST_PENDING_FN.into(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
    })
    .await
}

/// The rows matching `filter` (an object of list-pending's filters), following
/// `next_cursor` for at most [`MAX_PAGES`] pages; past the cap, the newest
/// holds are not seen.
async fn read_pages<F, Fut>(filter: Value, call: F) -> Result<Vec<Value>, ReadError>
where
    F: Fn(Value) -> Fut,
    Fut: Future<Output = Result<Value, Error>>,
{
    let mut rows = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut payload = filter.clone();
        payload["limit"] = json!(PAGE_LIMIT);
        if let Some(cursor) = &cursor {
            payload["cursor"] = json!(cursor);
        }
        let resp = match call(payload).await {
            Ok(resp) => resp,
            // Losing a gate between pages is a failed read.
            Err(Error::Remote { code, .. }) if cursor.is_none() && code == "function_not_found" => {
                return Err(ReadError::Absent);
            }
            Err(error) => {
                tracing::debug!(%error, "{LIST_PENDING_FN} failed; approval holds unknown");
                return Err(ReadError::Failed);
            }
        };
        let Some(page) = resp["pending"].as_array() else {
            tracing::debug!("{LIST_PENDING_FN} reply has no `pending`; approval holds unknown");
            return Err(ReadError::Failed);
        };
        rows.extend(page.iter().cloned());
        match resp["next_cursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => break,
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(sid: &str, cid: &str, at: i64, parent: Option<&str>) -> Value {
        let mut row = json!({
            "session_id": sid, "turn_id": "t", "function_call_id": cid,
            "function_id": "shell::run", "kind": "function", "pending_at": at,
            "depth": 0, "arguments_excerpt": {"cmd": "[redacted]"},
        });
        if let Some(parent) = parent {
            row["session_metadata"] = json!({ "parent_session_id": parent });
        }
        row
    }

    fn call(sid: &str, cid: &str, at: i64) -> PendingCall {
        PendingCall {
            session_id: sid.into(),
            function_call_id: cid.into(),
            function_id: "shell::run".into(),
            pending_at: at,
        }
    }

    #[test]
    fn index_files_a_call_under_its_session_and_its_parent() {
        let holds = index(&[
            row("wf_r_a@r0", "c1", 5, Some("chat")),
            row("sub", "c2", 7, Some("wf_r_a@r0")),
        ]);
        assert_eq!(
            holds["wf_r_a@r0"],
            vec![call("wf_r_a@r0", "c1", 5), call("sub", "c2", 7)]
        );
        assert_eq!(holds["sub"], vec![call("sub", "c2", 7)]);
        assert_eq!(holds["chat"], vec![call("wf_r_a@r0", "c1", 5)]);
    }

    #[test]
    fn index_skips_malformed_rows_and_a_parent_equal_to_the_session() {
        let mut no_cid = row("s", "c", 1, None);
        no_cid.as_object_mut().unwrap().remove("function_call_id");
        let holds = index(&[
            no_cid,
            json!("junk"),
            json!({"session_id": "s", "function_call_id": "c", "function_id": "f", "pending_at": "x"}),
            row("s", "c3", 3, Some("s")),
        ]);
        assert_eq!(holds, Holds::from([("s".into(), vec![call("s", "c3", 3)])]));
    }

    /// Prevents: hiding a failed approval check as an optional worker being absent.
    #[tokio::test]
    async fn only_a_missing_function_on_the_first_page_means_no_gate() {
        let missing = || Error::Remote {
            code: "function_not_found".into(),
            message: LIST_PENDING_FN.into(),
            stacktrace: None,
        };
        let first = read_pages(json!({}), |_| async { Err(missing()) }).await;
        assert_eq!(first, Err(ReadError::Absent));
        let later = read_pages(json!({}), |payload| async move {
            if payload["cursor"].is_null() {
                Ok(json!({"pending": [], "next_cursor": "p2"}))
            } else {
                Err(missing())
            }
        })
        .await;
        assert_eq!(later, Err(ReadError::Failed));
        for error in [Error::Timeout, Error::Handler("function_not_found".into())] {
            let result = read_pages(json!({}), |_| std::future::ready(Err(error.clone()))).await;
            assert_eq!(result, Err(ReadError::Failed));
        }
    }

    #[tokio::test]
    async fn read_pages_follows_the_cursor_and_rejects_an_unreadable_page() {
        let pages = |payload: Value| async move {
            assert_eq!(payload["limit"], 500);
            assert_eq!(
                payload["session_id"], "a",
                "the filter goes with every page"
            );
            Ok::<_, Error>(match payload["cursor"].as_str() {
                None => json!({"pending": [row("a", "c1", 1, None)], "next_cursor": "p2"}),
                Some("p2") => json!({"pending": [row("b", "c2", 2, None)]}),
                Some(other) => panic!("unexpected cursor {other}"),
            })
        };
        let rows = read_pages(json!({"session_id": "a"}), pages).await.unwrap();
        assert_eq!(index(&rows).keys().collect::<Vec<_>>(), ["a", "b"]);

        let odd = |_| async { Ok::<_, Error>(json!({"items": []})) };
        assert_eq!(read_pages(json!({}), odd).await, Err(ReadError::Failed));

        // A cursor that never ends stops at the page cap with what was read.
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let endless = |_| {
            let n = calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            async move {
                Ok::<_, Error>(json!({
                    "pending": [row(&format!("s{n}"), "c", 1, None)], "next_cursor": "more"
                }))
            }
        };
        assert_eq!(
            read_pages(json!({}), endless).await.unwrap().len(),
            MAX_PAGES
        );
        assert_eq!(calls.into_inner(), MAX_PAGES);
    }
}
