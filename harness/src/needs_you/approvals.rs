//! The Needs-you index's approval items: calls approval-gate holds for a
//! person. Its events are fire-and-forget, at-most-once and unordered, so
//! the live events keep the items current and `approval::list-pending` (the
//! gate's reconciliation read) corrects them at boot and on every engine
//! worker change (the gate restarting, or coming up after the harness).

use std::collections::BTreeMap;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{Capture, RegisterFunction, Source};
use serde_json::{Value, json};

use super::{Item, approval_draft, approval_item_id, place};
use crate::deps::Deps;
use crate::observed::Delivered;
use crate::types::message::AgentMessage;

pub const CREATED_FN: &str = "approval::on-pending-created";
pub const RESOLVED_FN: &str = "approval::on-pending-resolved";
pub const LIST_PENDING_FN: &str = "approval::list-pending";
pub const RESOLVE_FN: &str = "approval::resolve";
/// The observer target of both approval events.
pub const ON_APPROVAL_ID: &str = "harness::needs-you::on-approval";
/// `approval::list-pending`'s largest page.
const PAGE: u64 = 500;
/// The most pages a reconcile reads.
const MAX_PAGES: usize = 20;

/// Apply one approval event the gate called: `created` sets the held
/// call's item, `resolved` clears it.
pub async fn on_event(deps: &Deps, function_id: &str, event: &Value) {
    let event_name = function_id.rsplit("::").next().unwrap_or_default();
    match event_name {
        "on-pending-created" => {
            let Some(draft) = approval_draft(event) else {
                return;
            };
            let item = place(deps, draft).await;
            let change = deps.needs_you.approval_created(item);
            super::announce(deps, change).await;
        }
        "on-pending-resolved" => {
            let (Some(session_id), Some(function_call_id)) = (
                event.get("session_id").and_then(Value::as_str),
                event.get("function_call_id").and_then(Value::as_str),
            ) else {
                return;
            };
            let id = approval_item_id(session_id, function_call_id);
            let change = deps
                .needs_you
                .approval_resolved(&id, AgentMessage::now_ms());
            super::announce(deps, change).await;
        }
        _ => {}
    }
}

/// Every record the gate holds, across pages. `None` when the gate is not
/// there or the read failed: the items stay as they are.
async fn pending(deps: &Deps) -> Option<Vec<Value>> {
    if deps.function_known_absent(LIST_PENDING_FN).await {
        return None;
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
            Err(error) => {
                tracing::debug!(%error, "needs-you: approval::list-pending failed");
                return None;
            }
        };
        if let Some(list) = page.get("pending").and_then(Value::as_array) {
            records.extend(list.iter().cloned());
        }
        cursor = page
            .get("next_cursor")
            .and_then(Value::as_str)
            .filter(|next| !next.is_empty() && cursor.as_deref() != Some(*next))
            .map(str::to_owned);
        if cursor.is_none() {
            return Some(records);
        }
    }
    tracing::warn!(
        pages = MAX_PAGES,
        "needs-you: approval::list-pending has more pages than read"
    );
    Some(records)
}

/// Make the approval items what the gate holds now, leaving those a live
/// event changed meanwhile.
pub async fn reconcile(deps: &Deps) {
    let started = deps.needs_you.generation();
    let Some(records) = pending(deps).await else {
        return;
    };
    let mut items: BTreeMap<String, Item> = BTreeMap::new();
    for record in &records {
        if let Some(draft) = approval_draft(record) {
            let item = place(deps, draft).await;
            items.insert(item.id.clone(), item);
        }
    }
    let count = items.len();
    for event in deps.needs_you.reconcile_approvals(started, items) {
        deps.events.emit_needs_you(&event).await;
    }
    tracing::debug!(count, "needs-you: approval items reconciled with the gate");
}

/// Reconcile once now, then once per engine worker change (coalesced).
pub async fn run(deps: Arc<Deps>) {
    loop {
        reconcile(&deps).await;
        deps.kicks.needs_you.notified().await;
    }
}

/// Only the engine's delivery of an observed approval event reaches the
/// index: a direct call of the target could forge a held call.
fn is_activation() -> bool {
    iii_sdk::current_invocation().is_some_and(|ctx| ctx.activation.is_some())
}

/// Register [`ON_APPROVAL_ID`], observe both approval events with it, and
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
             resolves calls (the observer target of approval::on-pending-created and \
             approval::on-pending-resolved).",
        )
        .metadata(json!({ "internal": true })),
    );
    for source in [CREATED_FN, RESOLVED_FN] {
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
