//! The pending inbox records: `approval_pending/<session_id>/<function_call_id>`.
//! Deliberately ephemeral — a record exists only while a call is held.
//! Every record has an explicit deletion path (resolve, turn/session
//! purge), which is what keeps `state::list` O(live holds). One exception:
//! a floor-refused allow the harness had already settled clears a leftover
//! record to a `null` it does not delete (`resolve::settle_leftover`), which
//! readers skip and no purge reaches.

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

use crate::state;
use crate::types::PendingApprovalRecord;

pub const PENDING_SCOPE: &str = "approval_pending";

/// Callers validate ids first (no `/`); see types::validate_id.
pub fn pending_key(session_id: &str, function_call_id: &str) -> String {
    format!("{session_id}/{function_call_id}")
}

/// Tolerant parse: null/garbage → None (a corrupt record must not wedge
/// the inbox; turn/session purge collects orphaned records).
pub fn parse_record(value: &Value) -> Option<PendingApprovalRecord> {
    if value.is_null() {
        return None;
    }
    match serde_json::from_value::<PendingApprovalRecord>(value.clone()) {
        Ok(record) => Some(record),
        Err(e) => {
            tracing::warn!(error = %e, "unparseable approval_pending record; skipping");
            None
        }
    }
}

pub async fn get(
    iii: &IIIClient,
    session_id: &str,
    function_call_id: &str,
) -> Result<Option<PendingApprovalRecord>, Error> {
    Ok(read(iii, session_id, function_call_id)
        .await?
        .map(|(record, _)| record))
}

/// The record together with the value exactly as stored, which a later
/// [`swap`] expects so that fields this version does not know survive.
pub async fn read(
    iii: &IIIClient,
    session_id: &str,
    function_call_id: &str,
) -> Result<Option<(PendingApprovalRecord, Value)>, Error> {
    let reply = state::get(
        iii,
        PENDING_SCOPE,
        &pending_key(session_id, function_call_id),
    )
    .await?;
    Ok(parse_record(&reply).map(|record| (record, reply)))
}

/// Write `value` under the key only while it still holds `expected`
/// (`state::compare-and-set`). Returns whether the write happened: `false`
/// means another path settled or replaced the record meanwhile, and the
/// key keeps what that path wrote.
pub async fn swap(
    iii: &IIIClient,
    session_id: &str,
    function_call_id: &str,
    expected: &Value,
    value: Value,
) -> Result<bool, Error> {
    let reply = iii
        .call(CallRequest {
            function_id: "state::compare-and-set".into(),
            payload: json!({
                "scope": PENDING_SCOPE,
                "key": pending_key(session_id, function_call_id),
                "expected": expected,
                "value": value,
            }),
            action: None,
            timeout_ms: None,
        })
        .await?;
    Ok(reply
        .get("swapped")
        .and_then(Value::as_bool)
        .unwrap_or(false))
}

/// Whatever is stored under the call's key, a record that does not parse
/// included: the gate treats such a call as waiting, never as new.
pub async fn stored(
    iii: &IIIClient,
    session_id: &str,
    function_call_id: &str,
) -> Result<Option<Value>, Error> {
    let reply = state::get(
        iii,
        PENDING_SCOPE,
        &pending_key(session_id, function_call_id),
    )
    .await?;
    Ok((!reply.is_null()).then_some(reply))
}

/// Write the record. Returns the previous value when one existed (a
/// concurrent duplicate hold lost the race — the caller must not emit a
/// second `pending_created`).
pub async fn put(iii: &IIIClient, record: &PendingApprovalRecord) -> Result<Option<Value>, Error> {
    let reply = state::set(
        iii,
        PENDING_SCOPE,
        &pending_key(&record.session_id, &record.function_call_id),
        serde_json::to_value(record).unwrap_or(Value::Null),
    )
    .await?;
    let old = reply.get("old_value").cloned().unwrap_or(Value::Null);
    Ok(if old.is_null() { None } else { Some(old) })
}

/// The single deletion helper every lifecycle path funnels through —
/// deletion is the emit gate (approval-gate.md § Deletion is the emit
/// gate): only the caller that observed the live record emits
/// `pending_resolved`, so concurrent paths (a resolve racing a turn
/// abort) produce exactly one event per record.
///
/// Mechanics: `state::set null` is the atomic gate — the engine swaps the
/// value under its write lock and returns the prior one — but it stores a
/// literal null rather than deleting (engine kv semantics), so a
/// follow-up `state::delete` removes the tombstone and keeps the scope
/// list O(live). The delete is benign if it races: the gate already
/// decided emission.
pub async fn delete_with_gate(
    iii: &IIIClient,
    session_id: &str,
    function_call_id: &str,
) -> Result<Option<PendingApprovalRecord>, Error> {
    let key = pending_key(session_id, function_call_id);
    let reply = state::set(iii, PENDING_SCOPE, &key, Value::Null).await?;
    let old = reply.get("old_value").cloned().unwrap_or(Value::Null);
    if let Err(e) = state::delete(iii, PENDING_SCOPE, &key).await {
        // The null tombstone survives until the next delete attempt; it
        // is invisible to readers (parse_record skips nulls).
        tracing::warn!(key, error = %e, "tombstone cleanup failed");
    }
    Ok(parse_record(&old))
}

/// Full-scope scan, values-only (the engine's `state::list` contract).
/// Malformed/null values are skipped.
pub async fn list_all(iii: &IIIClient) -> Result<Vec<PendingApprovalRecord>, Error> {
    let reply = state::list(iii, PENDING_SCOPE).await?;
    let values = match reply {
        Value::Array(items) => items,
        Value::Null => Vec::new(),
        other => {
            tracing::warn!(?other, "unexpected state::list reply shape");
            Vec::new()
        }
    };
    Ok(values.iter().filter_map(parse_record).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn record(session_id: &str, call_id: &str) -> PendingApprovalRecord {
        PendingApprovalRecord {
            session_id: session_id.into(),
            turn_id: "t_1".into(),
            function_call_id: call_id.into(),
            function_id: "shell::run".into(),
            namespace: None,
            implicit_namespace: None,
            arguments_excerpt: json!({ "cmd": "ls" }),
            words: None,
            words_cut: false,
            every_time: false,
            why: None,
            removes: None,
            sends: None,
            pending_at: 100,
            session_title: None,
            session_description: None,
            session_metadata: None,
            depth: 0,
            assistant_excerpt: None,
            kind: crate::types::PendingKind::Function,
            access_request: None,
            approved: false,
        }
    }

    #[test]
    fn parse_record_skips_null_and_garbage() {
        assert!(parse_record(&Value::Null).is_none());
        assert!(parse_record(&json!("garbage")).is_none());
        assert_eq!(
            parse_record(&serde_json::to_value(record("s_1", "c_1")).unwrap())
                .unwrap()
                .session_id,
            "s_1"
        );
    }

    #[test]
    fn pending_record_without_the_mark_reads_as_not_approved() {
        let mut stored = serde_json::to_value(record("s_1", "c_1")).unwrap();
        stored.as_object_mut().unwrap().remove("approved");
        assert!(!parse_record(&stored).unwrap().approved);
    }
}
