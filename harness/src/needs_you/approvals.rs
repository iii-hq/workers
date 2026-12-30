//! The Needs-you index's approval items: calls approval-gate holds for a
//! person. Its events are fire-and-forget, at-most-once and unordered, so
//! the live events keep the items current and `approval::list-pending` (the
//! gate's reconciliation read) corrects them at boot, on every engine worker
//! change (the gate restarting, or coming up after the harness) and every
//! [`RECONCILE_EVERY`]. A gate that is gone holds nothing: its items clear.

use std::collections::BTreeMap;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{Capture, RegisterFunction, Source};
use serde_json::{Value, json};

use super::{Ended, Item, approval_draft, approval_item_id, place};
use crate::deps::Deps;
use crate::observed::Delivered;
use crate::types::message::AgentMessage;

pub const CREATED_FN: &str = "approval::on-pending-created";
pub const RESOLVED_FN: &str = "approval::on-pending-resolved";
pub const ANSWERED_FN: &str = "approval::on-answered";
pub const LIST_PENDING_FN: &str = "approval::list-pending";
pub const RESOLVE_FN: &str = "approval::resolve";
/// The observer target of the approval events.
pub const ON_APPROVAL_ID: &str = "harness::needs-you::on-approval";
/// `approval::list-pending`'s largest page.
const PAGE: u64 = 500;
/// The most pages a reconcile reads.
const MAX_PAGES: usize = 20;
/// How often the approval items are reconciled with the gate when no
/// engine worker change asks for it sooner.
pub const RECONCILE_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Apply one approval event the gate called: `created` sets the held
/// call's item, `resolved` clears the item of the hold it names, and
/// `answered` says what the person decided (for the activity's history; the
/// index keeps none).
pub async fn on_event(deps: &Deps, function_id: &str, event: &Value) {
    match function_id {
        CREATED_FN => {
            let Some(draft) = approval_draft(event) else {
                return;
            };
            let item = place(deps, draft).await;
            let change = deps
                .needs_you
                .approval_created(item, AgentMessage::now_ms());
            super::announce(deps, change).await;
        }
        RESOLVED_FN => {
            let (Some(session_id), Some(function_call_id)) = (
                event.get("session_id").and_then(Value::as_str),
                event.get("function_call_id").and_then(Value::as_str),
            ) else {
                return;
            };
            let id = approval_item_id(session_id, function_call_id);
            let now_ms = AgentMessage::now_ms();
            // Both by the gate's clock.
            let ms = |key: &str| event.get(key).and_then(Value::as_i64);
            let ended = Ended {
                pending_at: ms("pending_at"),
                at: ms("resolved_at").unwrap_or(now_ms),
            };
            let change = deps.needs_you.approval_resolved(&id, &ended, now_ms);
            super::announce(deps, change).await;
        }
        ANSWERED_FN => deps.activity.hold_answered(deps, event).await,
        _ => {}
    }
}

/// The namespace the gate holds a call in, which an answer must repeat to
/// allow it; `None` when the call is not held or has none.
pub(crate) async fn namespace_of(
    deps: &Deps,
    session_id: &str,
    function_call_id: &str,
) -> Option<String> {
    let held = pending(deps).await?;
    held.records
        .iter()
        .find(|record| {
            record.get("session_id").and_then(Value::as_str) == Some(session_id)
                && record.get("function_call_id").and_then(Value::as_str) == Some(function_call_id)
        })?
        .get("namespace")
        .and_then(Value::as_str)
        .filter(|namespace| !namespace.is_empty())
        .map(str::to_owned)
}

/// What the gate holds, as read.
pub(crate) struct Pending {
    pub records: Vec<Value>,
    /// Every page was read: an item missing from `records` is resolved.
    pub complete: bool,
}

/// Whether a call failed because the function is not registered.
fn not_registered(error: &Error) -> bool {
    match error {
        Error::Remote { code, .. } => {
            code.eq_ignore_ascii_case("not_found") || code == "function_not_found"
        }
        _ => false,
    }
}

/// Every record the gate holds, across pages. A gate that is not there
/// holds nothing (complete and empty). `None` when the read failed: the
/// items stay as they are.
async fn pending(deps: &Deps) -> Option<Pending> {
    let absent = Pending {
        records: Vec::new(),
        complete: true,
    };
    if deps.function_known_absent(LIST_PENDING_FN).await {
        return Some(absent);
    }
    let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
    let mut records = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut payload = json!({ "limit": PAGE });
        if let Some(cursor) = &cursor {
            payload["cursor"] = json!(cursor);
        }
        let page = deps
            .iii
            .call(iii_sdk::protocol::CallRequest {
                function_id: LIST_PENDING_FN.into(),
                payload,
                action: None,
                timeout_ms: Some(timeout_ms),
            })
            .await;
        let page = match page {
            Ok(page) => page,
            // Gone between the registry snapshot and the call.
            Err(error) if not_registered(&error) && cursor.is_none() => return Some(absent),
            Err(error) => {
                tracing::debug!(%error, "needs-you: approval::list-pending failed");
                return None;
            }
        };
        // A reply without the list says nothing of what the gate holds:
        // keep the items (`{"pending": []}` is an empty gate).
        let Some(list) = page.get("pending").and_then(Value::as_array) else {
            tracing::debug!("needs-you: approval::list-pending answered no pending list");
            return None;
        };
        records.extend(list.iter().cloned());
        cursor = page
            .get("next_cursor")
            .and_then(Value::as_str)
            .filter(|next| !next.is_empty() && cursor.as_deref() != Some(*next))
            .map(str::to_owned);
        if cursor.is_none() {
            return Some(Pending {
                records,
                complete: true,
            });
        }
    }
    tracing::warn!(
        pages = MAX_PAGES,
        "needs-you: approval::list-pending has more pages than read; no approval item clears"
    );
    Some(Pending {
        records,
        complete: false,
    })
}

/// Make the approval items what the gate holds now, leaving those a live
/// event changed meanwhile. A truncated read only adds and updates items.
pub async fn reconcile(deps: &Deps) {
    let started = deps.needs_you.generation();
    let Some(pending) = pending(deps).await else {
        return;
    };
    let mut items: BTreeMap<String, Item> = BTreeMap::new();
    for record in &pending.records {
        if let Some(draft) = approval_draft(record) {
            let item = place(deps, draft).await;
            items.insert(item.id.clone(), item);
        }
    }
    let count = items.len();
    // Every revision the batch takes is kept before any of it is visible.
    // When that mark cannot be kept, the batch waits for the next round:
    // the index stays as it was, and nothing is announced.
    let changes = count
        + if pending.complete {
            deps.needs_you.approval_count()
        } else {
            0
        };
    if !super::keep_revisions(deps, changes as u64).await {
        tracing::warn!(
            changes,
            "needs-you: the revision mark a reconcile needs could not be kept; the batch waits for the next round"
        );
        return;
    }
    let events = deps.needs_you.reconcile_approvals(
        started,
        items,
        pending.complete,
        AgentMessage::now_ms(),
    );
    super::announce(deps, events).await;
    tracing::debug!(count, "needs-you: approval items reconciled with the gate");
}

/// Reconcile once now, then on every engine worker change (coalesced) and
/// at least every [`RECONCILE_EVERY`].
pub async fn run(deps: Arc<Deps>) {
    loop {
        reconcile(&deps).await;
        next_round(&deps.kicks.needs_you).await;
    }
}

/// Until the next reconcile: an engine worker change (`kick`), or
/// [`RECONCILE_EVERY`] without one.
pub(crate) async fn next_round(kick: &tokio::sync::Notify) {
    let _ = tokio::time::timeout(RECONCILE_EVERY, kick.notified()).await;
}

/// Only the engine's delivery of an observed approval event reaches the
/// index: a direct call of the target could forge a held call.
fn is_activation() -> bool {
    iii_sdk::current_invocation().is_some_and(|ctx| ctx.activation.is_some())
}

/// Register [`ON_APPROVAL_ID`], observe the approval events with it, and
/// start the reconcile loop. The observers stay pending until the gate
/// registers its events.
pub fn register(deps: &Arc<Deps>) {
    let target_deps = deps.clone();
    deps.iii.register_function(
        ON_APPROVAL_ID,
        RegisterFunction::new_async(move |delivered: Delivered<Value>| {
            let deps = target_deps.clone();
            async move {
                if !is_activation() {
                    return Ok::<_, Error>(json!({ "ok": false }));
                }
                if let Some(event) = &delivered.output {
                    on_event(&deps, &delivered.function_id, event).await;
                }
                Ok::<_, Error>(json!({ "ok": true }))
            }
        })
        .description(
            "Internal: keep the Needs-you index's approval items as approval-gate holds and \
             resolves calls, and tell what a person answered (the observer target of \
             approval::on-pending-created, approval::on-pending-resolved and \
             approval::on-answered).",
        )
        .metadata(json!({ "internal": true })),
    );
    for source in [CREATED_FN, RESOLVED_FN, ANSWERED_FN] {
        let iii = deps.iii.clone();
        let _observer = crate::observers::keep(move || {
            iii.observe(
                Source::function(source).capture([Capture::Output]),
                ON_APPROVAL_ID,
            )
        });
    }
    tokio::spawn(run(deps.clone()));
    tracing::info!(
        function_id = ON_APPROVAL_ID,
        "needs-you: observing approval-gate's held calls"
    );
}
