//! `approval::resolve` — apply a human decision to a held call
//! (approval-gate.md § Decision flow). The decision flows into
//! `harness::function::resolve`, the transcript carries the durable outcome,
//! and the pending record dies with the resolution.
//!
//! The approval mark: before the resume, an `allow` on a `function` record
//! sets `approved: true` on the stored record with `state::compare-and-set`
//! against the value it read, so a later `approval::gate` binding of the same
//! call in the same turn continues instead of holding it again. A mark has a
//! single owner: only the resolve that wrote it resumes the call, removes it
//! on a failed resume and deletes the record afterwards. An `allow` that
//! reads a record already marked by another resolve, or whose swap fails
//! (another resolve marked or settled the record, or a new hold replaced it),
//! writes, resumes, deletes and emits nothing and answers `resolved: false`.
//! A failed resume removes the mark with the same compare-and-set, so a
//! record settled meanwhile is never revived and a later `allow` can own the
//! released record. A record left marked (a crashed owner, a failed unmark)
//! is settled by a `deny` or by turn/session cleanup, not by a retried
//! `allow`. After the resume the stored record counts as the one resolved
//! whether or not it carries the mark, so a `deny` settles a marked record.
//! `filesystem_access` records are never marked: their `allow` ignores the
//! `approved` field.
//!
//! An answer may name the hold it is for with `pending_at`. It is compared
//! with the record read, before anything else: when they differ, the answer
//! is `resolved: false` and nothing is written. `resolved` is then also false
//! when the harness no longer held the call; the record goes all the same. The
//! harness is not told `pending_at`: a `deny` sent while the call it is for
//! already runs can still settle the folder hold that call ends in.
//!
//! Crash ordering: `harness::function::resolve` FIRST, then delete, then
//! emit — a crash between the first two leaks one record until turn/session
//! cleanup; it can never lose a decision.
//!
//! A person's `allow` of a `function` record issues an approval receipt
//! (`crate::receipts`, in this worker's memory) just before the release and
//! withdraws it when the harness call ends.
//!
//! `filesystem_access` records (held by `approval::filesystem-access-watch`) additionally
//! apply `req.access_duration` on allow (spec-pr3-approval-gate.md § Resolve
//! orchestration): the root rides the release as a one-shot
//! `fs_scope.grants`. Once the harness took the answer, `session`/`always` also
//! install a durable `harness::filesystem::grant`, and `always` persists the
//! root into the `shell` deployment configuration, both best-effort. For a call
//! held in another namespace `session`/`always` act as `once`.
//! `access_duration` on a plain `function` record — or on a `deny` decision —
//! is ignored (logged).

use serde_json::{Value, json};

use super::Deps;
use crate::denial::{
    floor_guard_envelope, gate_unavailable_envelope, never_deny_envelope, render_text,
    user_deny_envelope,
};
use crate::error::ApprovalError;
use crate::filesystem_access_state;
use crate::harness;
use crate::ladder::{self, CallView, Denial};
use crate::pending;
use crate::receipts;
use crate::shell_config;
use crate::types::{
    AccessDuration, AccessRequest, DenialEnvelope, PendingApprovalRecord, PendingKind,
    PendingResolvedEvent, ResolveDecision, ResolveRequest, ResolveResponse, ResolvedOutcome,
    now_ms, validate_id,
};

pub async fn handle(deps: &Deps, req: ResolveRequest) -> Result<ResolveResponse, ApprovalError> {
    validate_id("session_id", &req.session_id)?;
    validate_id("function_call_id", &req.function_call_id)?;

    let iii = deps.iii.as_ref();
    let Some((record, stored)) = pending::read(iii, &req.session_id, &req.function_call_id)
        .await
        .map_err(|e| ApprovalError::StateUnavailable(format!("pending record read failed: {e}")))?
    else {
        // Unknown / already resolved is NOT an error — duplicate
        // decisions race benignly.
        return Ok(ResolveResponse {
            resolved: false,
            turn_resumed: None,
        });
    };
    resolve_record(deps, &req, record, stored).await
}

/// Apply `req` to `record`, read from the key as `stored`.
async fn resolve_record(
    deps: &Deps,
    req: &ResolveRequest,
    record: PendingApprovalRecord,
    stored: Value,
) -> Result<ResolveResponse, ApprovalError> {
    let iii = deps.iii.as_ref();

    if req.pending_at.is_some_and(|at| at != record.pending_at) {
        tracing::info!(
            session_id = %req.session_id,
            function_call_id = %req.function_call_id,
            pending_at = record.pending_at,
            "answer ignored: it names another hold of this call"
        );
        return Ok(ResolveResponse {
            resolved: false,
            turn_resumed: None,
        });
    }

    // An old surface shows no namespace, so it may not allow a call held in
    // another one. `deny` is always safe.
    if let (ResolveDecision::Allow, Some(ns), true) = (
        req.decision,
        record.namespace.as_deref(),
        allow_lacks_namespace_echo(&record, req.namespace.as_deref()),
    ) {
        return Err(ApprovalError::InvalidPayload(format!(
            "{} is held for namespace {ns}: allow it from a surface that shows the namespace",
            record.function_id
        )));
    }

    if req.access_duration.is_some() && record.kind != PendingKind::FilesystemAccess {
        tracing::warn!(
            session_id = %req.session_id,
            function_call_id = %req.function_call_id,
            function_id = %record.function_id,
            "access_duration ignored: pending record is not filesystem_access"
        );
    }

    // One owner per approval mark: a record another resolve already marked
    // is that resolve's to resume, unmark or delete. Stopping here keeps a
    // failed owner's unmark from withdrawing an approval this resolve would
    // otherwise act on.
    if req.decision == ResolveDecision::Allow
        && record.kind == PendingKind::Function
        && record.approved
    {
        tracing::info!(
            session_id = %req.session_id,
            function_call_id = %req.function_call_id,
            "allow ignored: the record is already marked approved by another resolve"
        );
        return Ok(ResolveResponse {
            resolved: false,
            turn_resumed: None,
        });
    }

    // `never` is lifted by nothing, a person's allow included: a call whose
    // function was put in the floor while it waited is refused at release,
    // as a redelivered step would be. With both floor lists empty this is
    // never the case.
    let floor = match req.decision {
        ResolveDecision::Allow => floor_refusal(deps, &record).await,
        ResolveDecision::Deny => None,
    };
    let payload = match &floor {
        Some(envelope) => deliver_envelope_payload(req, &record, envelope),
        None => build_payload(deps, req, &record).await,
    };

    // An allowed `function` record is marked approved before the resume,
    // so a later binding of `approval::gate` on the resumed call lets it
    // pass instead of holding it again. The mark is a compare-and-set
    // against the value read: a record another resolve settled or a
    // replaced hold meanwhile is never revived or marked, and this resolve
    // then stops as a duplicate decision.
    // A floor refusal delivers a deny, so it marks nothing.
    let marked = if req.decision == ResolveDecision::Allow
        && floor.is_none()
        && record.kind == PendingKind::Function
    {
        let mut marked = stored.clone();
        if let Some(fields) = marked.as_object_mut() {
            fields.insert("approved".into(), Value::Bool(true));
        }
        let swapped = pending::swap(
            iii,
            &req.session_id,
            &req.function_call_id,
            &stored,
            marked.clone(),
        )
        .await
        .map_err(|e| {
            ApprovalError::StateUnavailable(format!("pending record approval mark failed: {e}"))
        })?;
        if !swapped {
            return Ok(ResolveResponse {
                resolved: false,
                turn_resumed: None,
            });
        }
        Some(marked)
    } else {
        None
    };

    // An allow of a `function` call leaves a receipt the released
    // function can take once (`approval::receipt::consume`). It is issued
    // before the release, since the function runs during the harness call,
    // and withdrawn when that call ends, whether it worked or not: what the
    // function did not take by then it never will. Only an allow that
    // marked the record issues one.
    // The receipt comes from the gate's own copy of the call it held, and
    // only while the stored record still agrees with it: a record rewritten
    // in the state worker, or one the gate does not hold (it restarted since),
    // issues none.
    let decided_by = crate::deciders::caller_name();
    let issued = match (&req.decision, &floor, record.kind, &marked, &decided_by) {
        (ResolveDecision::Allow, None, PendingKind::Function, Some(_), Some(decider)) => {
            let named = crate::deciders::names(&deps.config().await.deciders, decider);
            deps.held.agrees(&record).map(|held| {
                deps.receipts.issue(receipts::for_allow(
                    &record,
                    &held,
                    now_ms(),
                    decider.clone(),
                    named,
                ))
            })
        }
        _ => None,
    };

    // The record is kept on failure — never delete before the harness
    // acknowledged. Its approval mark is removed, so the call is pending
    // again and a new decision can settle it.
    let released = harness::function_resolve(iii, payload).await;
    drop(issued);
    let reply = match released {
        Ok(reply) => {
            // Settled: the gate's copy goes with it.
            deps.held.forget(&req.session_id, &req.function_call_id);
            reply
        }
        Err(e) => {
            if let Some(marked) = &marked {
                unmark(iii, req, marked, stored).await;
            }
            return Err(ApprovalError::HarnessUnavailable(format!(
                "harness::function::resolve failed: {e}"
            )));
        }
    };
    let turn_resumed = reply
        .get("turn_resumed")
        .and_then(serde_json::Value::as_bool);
    // A floor refusal claims the record with no compare-and-set, so of two
    // allows that both met the floor, the one whose delivery the harness
    // found already settled (`resolved: false` there) reports it.
    let acknowledged = reply
        .get("resolved")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    // An answer that names no hold is told what it was told before.
    let resolved = acknowledged || req.pending_at.is_none();
    if floor.is_some() && !acknowledged {
        // A resolve that settled the call itself cleans up and reports the
        // real outcome once its own harness call returns: give it a head
        // start, so this one normally collects only what a failed delete
        // left. A settling call slower than the grace loses its event to
        // `aborted`.
        tokio::time::sleep(SETTLE_GRACE).await;
        settle_leftover(deps, req, &record).await;
        return Ok(ResolveResponse {
            resolved: false,
            turn_resumed,
        });
    }

    // Executing an approved call can synchronously hit another hold, most
    // notably the filesystem-access post-call hook. That follow-up replaces
    // the original record under the same session/call key before harness
    // returns. Delete only when the key still contains the record we resolved;
    // otherwise preserve the replacement. A verification failure is also
    // cleanup-only: the function has already executed, so returning an error
    // here could encourage a duplicate retry.
    let next_pending = match pending::get(iii, &req.session_id, &req.function_call_id).await {
        Ok(current) => current.filter(|current| !same_hold(current, &record)),
        Err(e) => {
            tracing::warn!(
                session_id = %req.session_id,
                function_call_id = %req.function_call_id,
                error = %e,
                "pending record verification failed after resolve; preserving it for retry or purge"
            );
            return Ok(ResolveResponse {
                resolved,
                turn_resumed,
            });
        }
    };

    if let Some(next) = &next_pending {
        tracing::info!(
            session_id = %req.session_id,
            function_call_id = %req.function_call_id,
            next_kind = ?next.kind,
            next_pending_at = next.pending_at,
            "approved call transitioned to a follow-up approval"
        );
    } else {
        match pending::delete_with_gate(iii, &req.session_id, &req.function_call_id).await {
            Ok(Some(deleted)) => {
                let (outcome, reason) = match (req.decision, &floor) {
                    // The call ended some other way: nothing was decided here.
                    _ if !acknowledged => (ResolvedOutcome::Aborted, None),
                    (_, Some(envelope)) => (ResolvedOutcome::Deny, Some(envelope.reason.clone())),
                    (ResolveDecision::Deny, None) => (ResolvedOutcome::Deny, req.reason.clone()),
                    (ResolveDecision::Allow, None) => (ResolvedOutcome::Allow, None),
                };
                deps.sink
                    .pending_resolved(&PendingResolvedEvent {
                        session_id: deleted.session_id,
                        turn_id: deleted.turn_id,
                        function_call_id: deleted.function_call_id,
                        function_id: deleted.function_id,
                        outcome,
                        reason,
                        decided_by: decided_by.filter(|_| acknowledged),
                        session_metadata: deleted.session_metadata,
                        resolved_at: now_ms(),
                    })
                    .await;
            }
            // A concurrent path already deleted (and emitted): exactly-once
            // emission is the gate's contract.
            Ok(None) => {}
            Err(e) => {
                // The decision reached the harness; retry or turn/session cleanup
                // will collect the orphaned record. Never fail resolve over cleanup.
                tracing::warn!(
                    session_id = %req.session_id,
                    function_call_id = %req.function_call_id,
                    error = %e,
                    "pending record delete failed after resolve; retry or purge will collect it"
                );
            }
        }
    }

    // These stay after the call, so only an answer the harness took leaves them.
    if acknowledged && floor.is_none() && req.decision == ResolveDecision::Allow {
        grant_for_longer(iii, req, &record).await;
    }

    Ok(ResolveResponse {
        resolved,
        turn_resumed,
    })
}

/// How long a floor-refused allow the harness found settled waits before it
/// collects what is left of the hold.
const SETTLE_GRACE: std::time::Duration = std::time::Duration::from_secs(1);

/// After a floor-refused allow the harness had already settled: remove a
/// record still left from that hold, so a retry after a failed delete is not
/// stuck, and emit its event once, with outcome `aborted` (the call ended
/// some other way, which this decision cannot know; when it races the
/// resolve that settled the call and wins, the one event says `aborted`
/// where that resolve would have said how). The removal is one
/// compare-and-set from the value read to `null`, so a record written in
/// between (a new hold under the same key) stays, and a record another
/// resolve has marked approved is left to that resolve. The `null` stays: a
/// later delete could remove a record written after it. Readers skip it, and
/// no purge reaches it (`state::list` returns no keys): the one exception to
/// every record having a deletion path, one per such settled refusal.
async fn settle_leftover(deps: &Deps, req: &ResolveRequest, record: &PendingApprovalRecord) {
    let iii = deps.iii.as_ref();
    let current = match pending::read(iii, &req.session_id, &req.function_call_id).await {
        Ok(Some(current)) => current,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(
                session_id = %req.session_id,
                function_call_id = %req.function_call_id,
                error = %e,
                "pending record read failed after a settled refusal; a retry or purge will collect it"
            );
            return;
        }
    };
    let (current, stored) = current;
    if current.approved || !same_hold(&current, record) {
        return;
    }
    match pending::swap(
        iii,
        &req.session_id,
        &req.function_call_id,
        &stored,
        Value::Null,
    )
    .await
    {
        Ok(true) => {
            deps.sink
                .pending_resolved(&PendingResolvedEvent {
                    session_id: current.session_id,
                    turn_id: current.turn_id,
                    function_call_id: current.function_call_id,
                    function_id: current.function_id,
                    outcome: ResolvedOutcome::Aborted,
                    reason: None,
                    decided_by: None,
                    session_metadata: current.session_metadata,
                    resolved_at: now_ms(),
                })
                .await;
        }
        Ok(false) => {}
        Err(e) => tracing::warn!(
            session_id = %req.session_id,
            function_call_id = %req.function_call_id,
            error = %e,
            "pending record removal failed after a settled refusal; a retry or purge will collect it"
        ),
    }
}

/// Whether `current` is the hold `record` describes, whether or not either
/// carries the approval mark: a concurrent allow may have marked it.
fn same_hold(current: &PendingApprovalRecord, record: &PendingApprovalRecord) -> bool {
    PendingApprovalRecord {
        approved: record.approved,
        ..current.clone()
    } == *record
}

/// Put the record back as it was read (`unmarked`) after a failed resume,
/// only while the key still holds the `marked` value this resolve wrote: a
/// record another resolve settled or replaced meanwhile stays as it is. A
/// failure is logged: the record is left marked, so a later `allow` stops
/// on it and a gate binding of the call still sees it as approved; a `deny`
/// or turn/session cleanup settles it.
async fn unmark(iii: &iii_sdk::IIIClient, req: &ResolveRequest, marked: &Value, unmarked: Value) {
    match pending::swap(
        iii,
        &req.session_id,
        &req.function_call_id,
        marked,
        unmarked,
    )
    .await
    {
        Ok(true) => {}
        Ok(false) => tracing::info!(
            session_id = %req.session_id,
            function_call_id = %req.function_call_id,
            "approval mark left as is: the record was settled or replaced meanwhile"
        ),
        Err(e) => tracing::warn!(
            session_id = %req.session_id,
            function_call_id = %req.function_call_id,
            error = %e,
            "approval mark removal failed after a failed resume"
        ),
    }
}

/// Build the `harness::function::resolve` payload for `req`/`record`.
/// `function` records (and `filesystem_access` records under `deny`) build the
/// same payload as before this feature existed; `filesystem_access` + `allow`
/// additionally applies `access_duration`.
async fn build_payload(deps: &Deps, req: &ResolveRequest, record: &PendingApprovalRecord) -> Value {
    match req.decision {
        ResolveDecision::Allow if record.kind == PendingKind::FilesystemAccess => {
            build_grant_allow_payload(req, record)
        }
        ResolveDecision::Allow => execute_payload(req, &record.turn_id, None),
        ResolveDecision::Deny if record.kind == PendingKind::FilesystemAccess => {
            build_grant_deny_payload(deps, req, record).await
        }
        ResolveDecision::Deny => deliver_denial_payload(req, record, req.reason.as_deref()),
    }
}

/// `grants` goes with every answer to a folder request, even one that names no
/// folder, and with no other: the harness tells the two apart by it.
fn execute_payload(req: &ResolveRequest, turn_id: &str, grants: Option<&[String]>) -> Value {
    let mut payload = json!({
        "session_id": req.session_id,
        "turn_id": turn_id,
        "function_call_id": req.function_call_id,
        "action": "execute",
    });
    if let Some(dirs) = grants {
        payload["fs_scope"] = json!({ "grants": dirs });
    }
    payload
}

/// The floor's refusal of `record`'s call, if the floor now covers it.
async fn floor_refusal(deps: &Deps, record: &PendingApprovalRecord) -> Option<DenialEnvelope> {
    let cfg = deps.config().await;
    let args = &record.arguments_excerpt;
    let view = CallView {
        session_id: &record.session_id,
        function_id: &record.function_id,
        namespace: record.namespace.as_deref(),
        implicit_namespace: record.implicit_namespace.as_deref(),
        arguments: args,
        limited: false,
    };
    let function_id = &record.function_id;
    Some(match ladder::floor_denial(&cfg, &view)? {
        Denial::Never { pattern } => never_deny_envelope(function_id, &pattern, args),
        Denial::FloorGuard => floor_guard_envelope(function_id, args),
        Denial::FloorInvalid { error } => gate_unavailable_envelope(
            function_id,
            &format!(
                "approval-gate cannot read its never / always_ask lists ({error}), so {function_id} is denied."
            ),
        ),
        // `floor_denial` gives only the three above.
        _ => return None,
    })
}

fn deliver_denial_payload(
    req: &ResolveRequest,
    record: &PendingApprovalRecord,
    reason: Option<&str>,
) -> Value {
    let envelope = user_deny_envelope(
        &record.function_id,
        reason,
        Some(record.arguments_excerpt.clone()),
    );
    deliver_envelope_payload(req, record, &envelope)
}

/// Deliver `envelope` to the held call as its error result.
fn deliver_envelope_payload(
    req: &ResolveRequest,
    record: &PendingApprovalRecord,
    envelope: &DenialEnvelope,
) -> Value {
    json!({
        "session_id": req.session_id,
        "turn_id": record.turn_id,
        "function_call_id": req.function_call_id,
        "action": "deliver",
        "is_error": true,
        "content": render_text(envelope),
        "details": envelope,
    })
}

/// `allow` on a `filesystem_access` record: the release carries the folder
/// whatever the `access_duration` is, [`grant_for_longer`] does the rest.
fn build_grant_allow_payload(req: &ResolveRequest, record: &PendingApprovalRecord) -> Value {
    let Some(grant) = &record.access_request else {
        // Defensive: a filesystem_access record without a access_request should
        // never happen (filesystem-access-watch always sets it), but a missing access request root
        // must not crash resolve — release the call with no folder.
        tracing::warn!(
            function_call_id = %req.function_call_id,
            "filesystem_access record missing access_request; releasing with no folder"
        );
        return execute_payload(req, &record.turn_id, Some(&[]));
    };

    let duration = folder_grant_duration(record, req.access_duration);
    if req.access_duration.is_some_and(|d| d != duration) {
        tracing::info!(
            function_id = %record.function_id,
            namespace = ?record.namespace,
            implicit_namespace = ?record.implicit_namespace,
            requested = ?req.access_duration,
            "filesystem grant for a call held in another namespace lasts one call"
        );
    }

    once_payload(req, &record.turn_id, grant)
}

/// `session` and `always` on a released `filesystem_access` record. Best-effort:
/// the call ran, so a failure only makes the next one ask again.
async fn grant_for_longer(
    iii: &iii_sdk::IIIClient,
    req: &ResolveRequest,
    record: &PendingApprovalRecord,
) {
    let Some(grant) = &record.access_request else {
        return;
    };
    let duration = folder_grant_duration(record, req.access_duration);
    if duration != AccessDuration::Once {
        apply_filesystem_grant(iii, &req.session_id, &grant.requested_root).await;
    }
    if duration == AccessDuration::Always {
        persist_host_root_best_effort(iii, &grant.requested_root).await;
    }
}

/// An `allow` for a call held in another namespace must echo that namespace.
fn allow_lacks_namespace_echo(record: &PendingApprovalRecord, echoed: Option<&str>) -> bool {
    record.namespace.is_some()
        && record.namespace != record.implicit_namespace
        && echoed != record.namespace.as_deref()
}

/// A folder grant is not per namespace: session/always would widen this
/// namespace's session and shell roots for another namespace's call.
fn folder_grant_duration(
    record: &PendingApprovalRecord,
    requested: Option<AccessDuration>,
) -> AccessDuration {
    if record.namespace.is_some() && record.namespace != record.implicit_namespace {
        AccessDuration::Once
    } else {
        requested.unwrap_or(AccessDuration::Once)
    }
}

fn once_payload(req: &ResolveRequest, turn_id: &str, grant: &AccessRequest) -> Value {
    execute_payload(
        req,
        turn_id,
        Some(std::slice::from_ref(&grant.requested_root)),
    )
}

async fn apply_filesystem_grant(iii: &iii_sdk::IIIClient, session_id: &str, requested_root: &str) {
    if let Err(e) = harness::filesystem_grant(iii, session_id, requested_root).await {
        tracing::warn!(
            session_id,
            requested_root,
            error = %e,
            "harness::filesystem::grant failed; the folder was open for this call only"
        );
    }
}

async fn persist_host_root_best_effort(iii: &iii_sdk::IIIClient, requested_root: &str) {
    if let Err(e) = shell_config::add_host_root(iii, requested_root).await {
        tracing::warn!(
            requested_root,
            error = %e,
            "best-effort shell fs.host_roots persist failed; the session-scoped grant (if any) still applies"
        );
    }
}

/// `deny` on a `filesystem_access` record: remember the denial for the rest of
/// the session BEFORE delivering, and default the reason to mention filesystem
/// access specifically.
async fn build_grant_deny_payload(
    deps: &Deps,
    req: &ResolveRequest,
    record: &PendingApprovalRecord,
) -> Value {
    let requested_root = record
        .access_request
        .as_ref()
        .map(|g| g.requested_root.as_str());
    if let Some(requested_root) = requested_root
        && let Err(e) =
            filesystem_access_state::add_denied(deps.iii.as_ref(), &req.session_id, requested_root)
                .await
    {
        tracing::warn!(
            session_id = %req.session_id,
            requested_root,
            error = %e,
            "denied-memory write failed; filesystem-access-watch may re-ask for this root again"
        );
    }

    let default_reason =
        requested_root.map(|root| format!("user denied filesystem access to {root}"));
    let reason = req
        .reason
        .as_deref()
        .filter(|r| !r.is_empty())
        .or(default_reason.as_deref());
    deliver_denial_payload(req, record, reason)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::pending::PENDING_SCOPE;
    use crate::testkit::{
        BootOpts, TestStack, log_push, log_snapshot, settle, state_get, state_set, wait_for,
        with_stack,
    };

    /// A decision is accepted only from a caller the configuration's
    /// `deciders` names: another worker is refused, and so is the
    /// harness, whatever the list says. Nothing changes either way.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_named_decider_records_a_decision() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let allow =
                json!({ "session_id": "s_1", "function_call_id": "c_1", "decision": "allow" });
            let full = json!({ "session_id": "s_1", "mode": "full" });
            let limits = json!({ "session_id": "s_1", "limits": true });
            for (name, why) in [
                ("some-worker", "is not in the gate's `deciders`"),
                ("harness", "never decides"),
                ("rbac-proxy:s_9:mcp-server", "never decides"),
            ] {
                // A list cannot admit it, by prefix either.
                if why == "never decides" {
                    let mut cfg = (*stack.config.read().await.clone()).clone();
                    cfg.deciders = vec!["*".into(), format!("{name}:")];
                    *stack.config.write().await = std::sync::Arc::new(cfg);
                }
                let other = iii_sdk::register_worker(&stack.url, crate::testkit::named(name));
                // A first call, so the engine knows the connection's name.
                crate::testkit::call(&other, "approval::list-pending", json!({}))
                    .await
                    .unwrap();
                for (function_id, payload) in [
                    ("approval::resolve", &allow),
                    ("approval::set-mode", &full),
                    ("approval::let-through", &limits),
                ] {
                    let refused = crate::testkit::call(&other, function_id, payload.clone())
                        .await
                        .unwrap_err()
                        .to_string();
                    assert!(
                        refused.contains("approval/not_a_decider"),
                        "{name}: {refused}"
                    );
                    assert!(refused.contains(why), "{name}: {refused}");
                }
                other.shutdown();
            }
            assert!(log_snapshot(&stack.harness_calls).is_empty());
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_object()
            );
            let settings = state_get(&stack.iii, crate::settings::SETTINGS_SCOPE, "s_1").await;
            assert!(settings.is_null(), "{settings}");

            // The test client may decide.
            let decided = crate::testkit::call(&stack.iii, "approval::resolve", allow)
                .await
                .unwrap();
            assert_eq!(decided["resolved"], json!(true), "{decided}");
        })
        .await;
    }

    /// Nobody may observe a function whose payload carries a held call's
    /// whole arguments; the others stay observable.
    #[tokio::test(flavor = "multi_thread")]
    async fn payload_functions_cannot_be_observed() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            for (function_id, observable) in [
                ("approval::gate", false),
                ("approval::get-pending", false),
                ("approval::receipt::consume", false),
                ("approval::list-pending", true),
            ] {
                let info = crate::testkit::call(
                    &stack.iii,
                    "engine::functions::info",
                    json!({ "function_id": function_id }),
                )
                .await
                .unwrap();
                let said = info
                    .pointer("/function/observable")
                    .or_else(|| info.get("observable"));
                assert_eq!(
                    said.and_then(serde_json::Value::as_bool).unwrap_or(true),
                    observable,
                    "{function_id}: {info}"
                );
            }
        })
        .await;
    }

    async fn seed_record(iii: &iii_sdk::IIIClient) {
        let record = PendingApprovalRecord {
            session_id: "s_1".into(),
            turn_id: "t_9".into(),
            function_call_id: "c_1".into(),
            function_id: "shell::run".into(),
            namespace: None,
            implicit_namespace: None,
            arguments_excerpt: json!({ "cmd": "ls" }),
            pending_at: 100,
            session_title: None,
            session_description: None,
            session_metadata: Some(serde_json::from_value(json!({ "owner": "u_1" })).unwrap()),
            depth: 0,
            assistant_excerpt: None,
            arguments_complete: None,
            held_by: None,
            arguments: None,
            held_by_gate: None,
            kind: PendingKind::Function,
            access_request: None,
            approved: false,
        };
        state_set(
            iii,
            PENDING_SCOPE,
            "s_1/c_1",
            serde_json::to_value(record).unwrap(),
        )
        .await;
    }

    fn filesystem_replacement() -> PendingApprovalRecord {
        PendingApprovalRecord {
            session_id: "s_1".into(),
            turn_id: "t_9".into(),
            function_call_id: "c_1".into(),
            function_id: "shell::run".into(),
            namespace: None,
            implicit_namespace: None,
            arguments_excerpt: json!({ "cmd": "ls" }),
            pending_at: 200,
            session_title: None,
            session_description: None,
            session_metadata: Some(serde_json::from_value(json!({ "owner": "u_1" })).unwrap()),
            depth: 0,
            assistant_excerpt: None,
            arguments_complete: None,
            held_by: None,
            arguments: None,
            held_by_gate: None,
            kind: PendingKind::FilesystemAccess,
            access_request: Some(AccessRequest {
                requested_root: "/private/tmp".into(),
                attempted_path: "/private/tmp".into(),
                error_code: "S215".into(),
            }),
            approved: false,
        }
    }

    fn req(decision: ResolveDecision, reason: Option<&str>) -> ResolveRequest {
        ResolveRequest {
            session_id: "s_1".into(),
            function_call_id: "c_1".into(),
            decision,
            reason: reason.map(str::to_string),
            access_duration: None,
            namespace: None,
            pending_at: None,
        }
    }

    fn held_in(namespace: Option<&str>, implicit: Option<&str>) -> PendingApprovalRecord {
        PendingApprovalRecord {
            namespace: namespace.map(str::to_string),
            implicit_namespace: implicit.map(str::to_string),
            ..filesystem_replacement()
        }
    }

    #[test]
    fn an_allow_for_another_namespace_must_echo_it() {
        let other = held_in(Some("laptop"), Some("default"));
        assert!(allow_lacks_namespace_echo(&other, None));
        assert!(allow_lacks_namespace_echo(&other, Some("default")));
        assert!(!allow_lacks_namespace_echo(&other, Some("laptop")));
        for own in [
            held_in(Some("default"), Some("default")),
            held_in(None, None),
            held_in(None, Some("default")),
        ] {
            assert!(!allow_lacks_namespace_echo(&own, None));
            assert!(!allow_lacks_namespace_echo(&own, Some("laptop")));
            assert!(!allow_lacks_namespace_echo(&own, Some("default")));
        }
    }

    #[test]
    fn a_folder_grant_for_another_namespace_lasts_one_call() {
        use AccessDuration::{Always, Once, Session};
        let other = held_in(Some("zz-a"), Some("default"));
        assert_eq!(folder_grant_duration(&other, Some(Session)), Once);
        assert_eq!(folder_grant_duration(&other, Some(Always)), Once);
        for own in [
            held_in(Some("default"), Some("default")),
            held_in(None, None),
            held_in(None, Some("default")),
        ] {
            assert_eq!(folder_grant_duration(&own, Some(Session)), Session);
            assert_eq!(folder_grant_duration(&own, Some(Always)), Always);
            assert_eq!(folder_grant_duration(&own, None), Once);
        }
    }

    /// The harness knows the answer to a folder request by its `fs_scope`, so
    /// one for a request that names no folder carries it too.
    #[test]
    fn a_folder_answer_always_carries_fs_scope() {
        let with_folder = filesystem_replacement();
        let no_folder = PendingApprovalRecord {
            access_request: None,
            ..filesystem_replacement()
        };
        for (record, grants) in [
            (with_folder, json!(["/private/tmp"])),
            (no_folder, json!([])),
        ] {
            let payload = build_grant_allow_payload(&req(ResolveDecision::Allow, None), &record);
            assert_eq!(payload["action"], json!("execute"));
            assert_eq!(payload["fs_scope"]["grants"], grants);
        }
    }

    /// `never` is lifted by nothing, a person's allow included: a call put in
    /// the floor while it waited is refused at release, not run.
    #[tokio::test(flavor = "multi_thread")]
    async fn allow_refuses_a_call_put_in_never_while_it_waited() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                never: vec!["shell::*".into()],
                ..crate::config::WorkerConfig::default()
            });
            let res = handle(&stack.deps, req(ResolveDecision::Allow, None))
                .await
                .unwrap();
            assert!(res.resolved);

            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness.len(), 1);
            assert_eq!(harness[0]["action"], json!("deliver"));
            assert_eq!(harness[0]["is_error"], json!(true));
            let reason = harness[0]["details"]["reason"].as_str().unwrap();
            assert!(reason.contains("in `never`"), "{reason}");
            let denied = wait_for(2_000, || {
                log_snapshot(&stack.resolved).iter().any(|e| {
                    e["outcome"] == json!("deny")
                        && e["reason"]
                            .as_str()
                            .is_some_and(|r| r.contains("in `never`"))
                })
            })
            .await;
            assert!(denied, "{:?}", log_snapshot(&stack.resolved));
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
        })
        .await;
    }

    /// An allow the floor refuses, whose delivery the harness finds already
    /// settled, reports `resolved: false` and still removes the record of that
    /// hold, emitting once with outcome `aborted`: the call ended some other
    /// way, which this decision cannot know.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_allow_the_harness_found_settled_answers_false_and_still_cleans_up() {
        with_stack(
            BootOpts::needs_approval().settled_function_resolve(),
            |stack| async move {
                seed_record(&stack.iii).await;
                *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                    never: vec!["shell::*".into()],
                    ..crate::config::WorkerConfig::default()
                });
                let res = handle(&stack.deps, req(ResolveDecision::Allow, None))
                    .await
                    .unwrap();
                assert!(!res.resolved);
                // A record the harness no longer holds goes, and its event goes
                // out once: a retry after a failed delete is not stuck.
                assert!(
                    state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                        .await
                        .is_null()
                );
                let emitted = wait_for(2000, || log_snapshot(&stack.resolved).len() == 1).await;
                assert!(emitted, "{:?}", log_snapshot(&stack.resolved));
                assert_eq!(
                    log_snapshot(&stack.resolved)[0]["outcome"],
                    json!("aborted")
                );
                // A second refused allow finds nothing more to clean or say.
                let again = handle(&stack.deps, req(ResolveDecision::Allow, None))
                    .await
                    .unwrap();
                assert!(!again.resolved);
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                assert_eq!(log_snapshot(&stack.resolved).len(), 1);
            },
        )
        .await;
    }

    /// A record another resolve has marked approved belongs to that resolve:
    /// a floor-refused allow the harness found settled leaves it and says
    /// nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_settled_refusal_leaves_a_record_another_resolve_marked() {
        with_stack(
            BootOpts::needs_approval().settled_function_resolve(),
            |stack| async move {
                seed_record(&stack.iii).await;
                let mut marked = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
                marked["approved"] = json!(true);
                *stack.config.write().await = std::sync::Arc::new(crate::config::WorkerConfig {
                    never: vec!["shell::*".into()],
                    ..crate::config::WorkerConfig::default()
                });
                // Another resolve marks the record while this one waits out
                // its grace, after its first read found it unmarked.
                let iii = stack.iii.clone();
                let mark = marked.clone();
                let marking = tokio::spawn(async move {
                    tokio::time::sleep(SETTLE_GRACE / 3).await;
                    state_set(&iii, PENDING_SCOPE, "s_1/c_1", mark).await;
                });
                let res = handle(&stack.deps, req(ResolveDecision::Allow, None))
                    .await
                    .unwrap();
                marking.await.unwrap();
                assert!(!res.resolved);
                assert_eq!(
                    state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                    marked
                );
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                assert!(log_snapshot(&stack.resolved).is_empty());
            },
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn allow_releases_via_action_execute() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let res = handle(&stack.deps, req(ResolveDecision::Allow, None))
                .await
                .unwrap();
            assert!(res.resolved);
            assert_eq!(res.turn_resumed, Some(true));

            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness.len(), 1);
            assert_eq!(harness[0]["action"], json!("execute"));
            assert_eq!(harness[0]["turn_id"], json!("t_9"));
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_allow_marks_the_record_approved_before_resuming() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            handle(&stack.deps, req(ResolveDecision::Allow, None))
                .await
                .unwrap();
            let seen = log_snapshot(&stack.pending_at_resolve);
            assert_eq!(seen[0]["approved"], json!(true));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_allow_deletes_the_approved_record_after_resume() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            handle(&stack.deps, req(ResolveDecision::Allow, None))
                .await
                .unwrap();
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_removes_the_mark_when_the_harness_call_fails() {
        with_stack(
            BootOpts::needs_approval().failing_function_resolve(),
            |stack| async move {
                seed_record(&stack.iii).await;
                let before = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
                let res = handle(&stack.deps, req(ResolveDecision::Allow, None)).await;
                assert!(
                    matches!(res, Err(ApprovalError::HarnessUnavailable(_))),
                    "{res:?}"
                );
                assert_eq!(
                    state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                    before
                );
            },
        )
        .await;
    }

    /// The seeded record as a resolve reads it, before anything races it.
    async fn read_seeded(iii: &iii_sdk::IIIClient) -> (PendingApprovalRecord, Value) {
        pending::read(iii, "s_1", "c_1")
            .await
            .unwrap()
            .expect("seeded record")
    }

    fn with_mark(stored: &Value) -> Value {
        let mut marked = stored.clone();
        marked["approved"] = json!(true);
        marked
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_allow_does_not_revive_a_record_resolved_meanwhile() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let (record, stored) = read_seeded(&stack.iii).await;
            // A concurrent deny settles and deletes the record after the
            // allow read it.
            assert!(
                handle(&stack.deps, req(ResolveDecision::Deny, Some("no")))
                    .await
                    .unwrap()
                    .resolved
            );
            assert!(wait_for(3_000, || !log_snapshot(&stack.resolved).is_empty()).await);

            let allow = req(ResolveDecision::Allow, None);
            let res = resolve_record(&stack.deps, &allow, record, stored)
                .await
                .unwrap();

            assert!(!res.resolved);
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
            assert_eq!(log_snapshot(&stack.harness_calls).len(), 1, "deny only");
            settle().await;
            let resolved = log_snapshot(&stack.resolved);
            assert_eq!(resolved.len(), 1, "{resolved:?}");
            assert_eq!(resolved[0]["outcome"], json!("deny"));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_allow_stops_when_the_record_changed_before_the_mark() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let (record, stored) = read_seeded(&stack.iii).await;
            let replacement = serde_json::to_value(filesystem_replacement()).unwrap();
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", replacement.clone()).await;

            let allow = req(ResolveDecision::Allow, None);
            let res = resolve_record(&stack.deps, &allow, record, stored)
                .await
                .unwrap();

            assert!(!res.resolved);
            assert_eq!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                replacement
            );
            assert!(log_snapshot(&stack.harness_calls).is_empty());
            settle().await;
            assert!(log_snapshot(&stack.resolved).is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_unmark_does_not_revive_a_settled_record() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let (_, stored) = read_seeded(&stack.iii).await;
            // The allow marked the record, then its resume failed; a
            // concurrent deny settled and deleted it in between.
            let marked = with_mark(&stored);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", marked.clone()).await;
            assert!(
                handle(&stack.deps, req(ResolveDecision::Deny, None))
                    .await
                    .unwrap()
                    .resolved
            );

            unmark(
                &stack.iii,
                &req(ResolveDecision::Allow, None),
                &marked,
                stored,
            )
            .await;

            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_deny_settles_a_record_another_resolve_marked() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let (record, stored) = read_seeded(&stack.iii).await;
            // A concurrent allow marks the record after the deny read it.
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", with_mark(&stored)).await;

            let deny = req(ResolveDecision::Deny, Some("no"));
            let res = resolve_record(&stack.deps, &deny, record, stored)
                .await
                .unwrap();

            assert!(res.resolved);
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
            assert!(wait_for(3_000, || !log_snapshot(&stack.resolved).is_empty()).await);
            settle().await;
            let resolved = log_snapshot(&stack.resolved);
            assert_eq!(resolved.len(), 1, "{resolved:?}");
            assert_eq!(resolved[0]["outcome"], json!("deny"));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_allow_leaves_a_record_another_resolve_marked() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let (_, stored) = read_seeded(&stack.iii).await;
            let marked = with_mark(&stored);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", marked.clone()).await;

            let res = handle(&stack.deps, req(ResolveDecision::Allow, None))
                .await
                .unwrap();

            assert!(!res.resolved);
            assert_eq!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                marked
            );
            assert!(log_snapshot(&stack.harness_calls).is_empty());
            settle().await;
            assert!(log_snapshot(&stack.resolved).is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_allow_stops_when_another_allow_marked_first() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let (record, stored) = read_seeded(&stack.iii).await;
            // Another allow marks the record after this one read it
            // unmarked, before this one's compare-and-set.
            let marked = with_mark(&stored);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", marked.clone()).await;

            let allow = req(ResolveDecision::Allow, None);
            let res = resolve_record(&stack.deps, &allow, record, stored)
                .await
                .unwrap();

            assert!(!res.resolved);
            assert_eq!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                marked
            );
            assert!(log_snapshot(&stack.harness_calls).is_empty());
            settle().await;
            assert!(log_snapshot(&stack.resolved).is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_failed_owner_leaves_the_record_unmarked() {
        with_stack(
            BootOpts::needs_approval().failing_function_resolve(),
            |stack| async move {
                seed_record(&stack.iii).await;
                let res = handle(&stack.deps, req(ResolveDecision::Allow, None)).await;
                assert!(
                    matches!(res, Err(ApprovalError::HarnessUnavailable(_))),
                    "{res:?}"
                );

                let (record, _) = pending::read(&stack.iii, "s_1", "c_1")
                    .await
                    .unwrap()
                    .expect("the record stays pending");
                assert!(!record.approved);
            },
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_new_allow_settles_a_record_its_failed_owner_released() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let (_, stored) = read_seeded(&stack.iii).await;
            // The owner marked the record, its resume failed and its unmark
            // released the record.
            let marked = with_mark(&stored);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", marked.clone()).await;
            let allow = req(ResolveDecision::Allow, None);
            unmark(&stack.iii, &allow, &marked, stored).await;

            let res = handle(&stack.deps, allow).await.unwrap();

            assert!(res.resolved);
            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness.len(), 1, "{harness:?}");
            assert_eq!(harness[0]["action"], json!("execute"));
            assert!(
                state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                    .await
                    .is_null()
            );
            assert!(wait_for(3_000, || !log_snapshot(&stack.resolved).is_empty()).await);
            settle().await;
            let resolved = log_snapshot(&stack.resolved);
            assert_eq!(resolved.len(), 1, "{resolved:?}");
            assert_eq!(resolved[0]["outcome"], json!("allow"));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_rejects_an_invalid_allow_before_the_mark_check() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let mut held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            held["namespace"] = json!("laptop");
            held["implicit_namespace"] = json!("default");
            held["approved"] = json!(true);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", held).await;

            let res = handle(&stack.deps, req(ResolveDecision::Allow, None)).await;

            assert!(
                matches!(res, Err(ApprovalError::InvalidPayload(_))),
                "{res:?}"
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_old_surface_cannot_allow_a_call_held_in_another_namespace() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let mut held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            held["namespace"] = json!("laptop");
            held["implicit_namespace"] = json!("default");
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", held).await;

            // An old surface sends no namespace.
            let old = handle(&stack.deps, req(ResolveDecision::Allow, None)).await;
            assert!(
                matches!(old, Err(ApprovalError::InvalidPayload(_))),
                "{old:?}"
            );
            assert!(log_snapshot(&stack.harness_calls).is_empty());

            let echoed = ResolveRequest {
                namespace: Some("laptop".into()),
                ..req(ResolveDecision::Allow, None)
            };
            assert!(handle(&stack.deps, echoed).await.unwrap().resolved);
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_old_surface_can_always_deny_a_call_held_in_another_namespace() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let mut held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            held["namespace"] = json!("laptop");
            held["implicit_namespace"] = json!("default");
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", held).await;

            let res = handle(&stack.deps, req(ResolveDecision::Deny, Some("no")))
                .await
                .unwrap();
            assert!(res.resolved);
            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness[0]["action"], json!("deliver"));
            assert_eq!(harness[0]["is_error"], json!(true));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn allow_preserves_a_followup_approval_created_during_execution() {
        let replacement = filesystem_replacement();
        let replacement_value = serde_json::to_value(&replacement).unwrap();
        with_stack(
            BootOpts::needs_approval().replacing_pending_on_resolve(replacement_value.clone()),
            |stack| async move {
                seed_record(&stack.iii).await;

                let res = handle(&stack.deps, req(ResolveDecision::Allow, None))
                    .await
                    .unwrap();

                assert!(res.resolved);
                assert_eq!(res.turn_resumed, Some(false));
                assert_eq!(
                    state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                    replacement_value,
                    "the follow-up approval must remain actionable"
                );
                assert!(
                    log_snapshot(&stack.resolved).is_empty(),
                    "the replacement must not be cleared as the old approval"
                );
            },
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn deny_delivers_an_is_error_denial_envelope() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            handle(&stack.deps, req(ResolveDecision::Deny, Some("too risky")))
                .await
                .unwrap();
            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness[0]["action"], json!("deliver"));
            assert_eq!(harness[0]["is_error"], json!(true));
            assert_eq!(harness[0]["content"][0]["text"], json!("too risky"));
        })
        .await;
    }

    /// An answer to the hold of `pending_at`; the seeded records are held at
    /// 100.
    fn answer(decision: ResolveDecision, pending_at: i64) -> ResolveRequest {
        ResolveRequest {
            pending_at: Some(pending_at),
            ..req(decision, None)
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_answer_for_another_hold_changes_nothing() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            for decision in [ResolveDecision::Allow, ResolveDecision::Deny] {
                let res = handle(&stack.deps, answer(decision, 99)).await.unwrap();
                assert!(!res.resolved, "{decision:?}");
                assert_eq!(
                    state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await,
                    held,
                    "{decision:?}"
                );
            }
            settle().await;
            assert!(log_snapshot(&stack.harness_calls).is_empty());
            assert!(log_snapshot(&stack.resolved).is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_answer_for_this_hold_settles_it() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            for decision in [ResolveDecision::Allow, ResolveDecision::Deny] {
                seed_record(&stack.iii).await;
                let res = handle(&stack.deps, answer(decision, 100)).await.unwrap();
                assert!(res.resolved, "{decision:?}");
            }
            assert_eq!(log_snapshot(&stack.harness_calls).len(), 2);
        })
        .await;
    }

    /// The record outlived the hold: the call ended before the answer reached
    /// the harness. It goes all the same, and nobody is told it was decided.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_answer_the_harness_did_not_take_decides_nothing_and_cleans_up() {
        with_stack(
            BootOpts::needs_approval().settled_function_resolve(),
            |stack| async move {
                for decision in [ResolveDecision::Allow, ResolveDecision::Deny] {
                    seed_record(&stack.iii).await;
                    let answered = handle(&stack.deps, answer(decision, 100));
                    let res = crate::testkit::as_caller("iii-cli:call", answered)
                        .await
                        .unwrap();
                    assert!(!res.resolved, "{decision:?}");
                    assert!(
                        state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1")
                            .await
                            .is_null(),
                        "{decision:?}"
                    );
                }
                assert!(wait_for(3_000, || log_snapshot(&stack.resolved).len() == 2).await);
                for event in log_snapshot(&stack.resolved) {
                    assert_eq!(event["outcome"], json!("aborted"), "{event}");
                    assert!(event.get("decided_by").is_none(), "{event}");
                }
                // An answer that names no hold is told what it was told before.
                seed_record(&stack.iii).await;
                let unnamed = req(ResolveDecision::Allow, None);
                assert!(handle(&stack.deps, unnamed).await.unwrap().resolved);
            },
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unknown_call_returns_resolved_false() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let res = handle(&stack.deps, req(ResolveDecision::Allow, None))
                .await
                .unwrap();
            assert!(!res.resolved);
            assert!(log_snapshot(&stack.harness_calls).is_empty());
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn invalid_ids_are_rejected() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let err = handle(
                &stack.deps,
                ResolveRequest {
                    session_id: "s/1".into(),
                    function_call_id: "c_1".into(),
                    decision: ResolveDecision::Allow,
                    reason: None,
                    access_duration: None,
                    namespace: None,
                    pending_at: None,
                },
            )
            .await
            .unwrap_err();
            assert_eq!(err.code(), "approval/invalid_payload");
        })
        .await;
    }

    // -----------------------------------------------------------------
    // filesystem_access + access_duration
    // -----------------------------------------------------------------

    async fn seed_filesystem_access_record(iii: &iii_sdk::IIIClient, requested_root: &str) {
        let record = PendingApprovalRecord {
            session_id: "s_1".into(),
            turn_id: "t_9".into(),
            function_call_id: "c_1".into(),
            function_id: "shell::fs::read".into(),
            namespace: None,
            implicit_namespace: None,
            arguments_excerpt: json!({ "path": requested_root }),
            pending_at: 100,
            session_title: None,
            session_description: None,
            session_metadata: None,
            depth: 0,
            assistant_excerpt: None,
            arguments_complete: None,
            held_by: None,
            arguments: None,
            held_by_gate: None,
            kind: PendingKind::FilesystemAccess,
            access_request: Some(AccessRequest {
                requested_root: requested_root.to_string(),
                attempted_path: format!("{requested_root}/x"),
                error_code: "S215".to_string(),
            }),
            approved: false,
        };
        state_set(
            iii,
            PENDING_SCOPE,
            "s_1/c_1",
            serde_json::to_value(record).unwrap(),
        )
        .await;
    }

    fn grant_req(scope: Option<AccessDuration>) -> ResolveRequest {
        ResolveRequest {
            session_id: "s_1".into(),
            function_call_id: "c_1".into(),
            decision: ResolveDecision::Allow,
            reason: None,
            access_duration: scope,
            namespace: None,
            pending_at: None,
        }
    }

    /// Fake `harness::filesystem::grant`, logging to `stack.harness_calls`
    /// tagged so a test can tell it apart from `harness::function::resolve`
    /// deliveries.
    fn register_filesystem_grant_fake(stack: &TestStack, fail: bool) {
        let iii = stack.iii.clone();
        let log = stack.harness_calls.clone();
        iii.register_function(
            "harness::filesystem::grant",
            iii_sdk::RegisterFunction::new_async(move |req: Value| {
                let log = log.clone();
                async move {
                    if fail {
                        return Err(iii_sdk::errors::Error::Handler("boom".into()));
                    }
                    let mut tagged = req.clone();
                    tagged["__fn"] = json!("harness::filesystem::grant");
                    log_push(&log, tagged);
                    let root = req.get("root").cloned().unwrap_or(Value::Null);
                    Ok::<_, iii_sdk::errors::Error>(json!({
                        "session_id": req.get("session_id"),
                        "roots": [root],
                    }))
                }
            }),
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn once_scope_carries_fs_scope_grants_and_does_not_call_filesystem_grant() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_filesystem_access_record(&stack.iii, "/a/b").await;
            register_filesystem_grant_fake(&stack, false);

            let res = handle(&stack.deps, grant_req(Some(AccessDuration::Once)))
                .await
                .unwrap();
            assert!(res.resolved);

            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness.len(), 1, "only function::resolve, no grant call");
            assert_eq!(harness[0]["action"], json!("execute"));
            assert_eq!(harness[0]["fs_scope"]["grants"], json!(["/a/b"]));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn resolve_filesystem_access_allow_ignores_the_mark() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_filesystem_access_record(&stack.iii, "/a/b").await;
            let mut held = state_get(&stack.iii, PENDING_SCOPE, "s_1/c_1").await;
            held["approved"] = json!(true);
            state_set(&stack.iii, PENDING_SCOPE, "s_1/c_1", held).await;
            register_filesystem_grant_fake(&stack, false);

            let res = handle(&stack.deps, grant_req(Some(AccessDuration::Once)))
                .await
                .unwrap();

            assert!(res.resolved);
            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness.len(), 1, "{harness:?}");
            assert_eq!(harness[0]["action"], json!("execute"));
            assert_eq!(harness[0]["fs_scope"]["grants"], json!(["/a/b"]));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_answer_for_another_hold_grants_and_remembers_nothing() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_filesystem_access_record(&stack.iii, "/a/b").await;
            register_filesystem_grant_fake(&stack, false);

            let allow = ResolveRequest {
                pending_at: Some(99),
                ..grant_req(Some(AccessDuration::Session))
            };
            assert!(!handle(&stack.deps, allow).await.unwrap().resolved);
            let deny = answer(ResolveDecision::Deny, 99);
            assert!(!handle(&stack.deps, deny).await.unwrap().resolved);

            let harness = log_snapshot(&stack.harness_calls);
            assert!(harness.is_empty(), "{harness:?}");
            let denied = state_get(&stack.iii, filesystem_access_state::DENIED_SCOPE, "s_1").await;
            assert!(denied.is_null(), "{denied}");
        })
        .await;
    }

    /// A folder opened for longer stays open after the call, so only an `allow`
    /// the harness took opens one: not one for a call that already runs or is
    /// over, not one whose release failed, and not one the floor refuses.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_answer_the_harness_did_not_take_opens_nothing() {
        for (opts, never) in [
            (BootOpts::needs_approval().settled_function_resolve(), ""),
            (BootOpts::needs_approval().failing_function_resolve(), ""),
            (BootOpts::needs_approval(), "shell::*"),
        ] {
            with_stack(opts, |stack| async move {
                if !never.is_empty() {
                    *stack.config.write().await =
                        std::sync::Arc::new(crate::config::WorkerConfig {
                            never: vec![never.into()],
                            ..crate::config::WorkerConfig::default()
                        });
                }
                register_shell_configuration(&stack).await;
                register_filesystem_grant_fake(&stack, false);
                for scope in [AccessDuration::Session, AccessDuration::Always] {
                    for pending_at in [Some(100), None] {
                        seed_filesystem_access_record(&stack.iii, "/a/b").await;
                        let answer = ResolveRequest {
                            pending_at,
                            ..grant_req(Some(scope))
                        };
                        let _ = handle(&stack.deps, answer).await;
                    }
                }

                let calls = log_snapshot(&stack.harness_calls);
                assert_eq!(calls.len(), 4, "one release each, no grant: {calls:?}");
                let shell_cfg = crate::testkit::call(
                    &stack.iii,
                    "configuration::get",
                    json!({ "id": "project-ide-custom", "raw": true }),
                )
                .await
                .unwrap();
                assert!(shell_cfg["value"]["fs"].is_null(), "{shell_cfg}");
            })
            .await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn default_access_duration_behaves_like_once() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_filesystem_access_record(&stack.iii, "/a/b").await;
            register_filesystem_grant_fake(&stack, false);

            handle(&stack.deps, grant_req(None)).await.unwrap();

            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness[0]["fs_scope"]["grants"], json!(["/a/b"]));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn session_scope_releases_with_the_folder_and_then_grants_it() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_filesystem_access_record(&stack.iii, "/a/b").await;
            register_filesystem_grant_fake(&stack, false);

            handle(&stack.deps, grant_req(Some(AccessDuration::Session)))
                .await
                .unwrap();

            let calls = log_snapshot(&stack.harness_calls);
            assert_eq!(calls.len(), 2, "{calls:?}");
            assert_eq!(calls[0]["action"], json!("execute"));
            assert_eq!(calls[0]["fs_scope"]["grants"], json!(["/a/b"]));
            assert_eq!(calls[1]["__fn"], json!("harness::filesystem::grant"));
            assert_eq!(calls[1]["root"], json!("/a/b"));
            assert_eq!(calls[1]["session_id"], json!("s_1"));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn session_scope_still_runs_the_call_when_the_grant_fails() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_filesystem_access_record(&stack.iii, "/a/b").await;
            register_filesystem_grant_fake(&stack, true);

            let res = handle(&stack.deps, grant_req(Some(AccessDuration::Session)))
                .await
                .unwrap();
            assert!(
                res.resolved,
                "the release still happens despite the grant failure"
            );

            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness.len(), 1);
            assert_eq!(harness[0]["action"], json!("execute"));
            assert_eq!(harness[0]["fs_scope"]["grants"], json!(["/a/b"]));
        })
        .await;
    }

    /// An IDE whose shell configuration an `always` grant writes `fs.host_roots` into.
    async fn register_shell_configuration(stack: &TestStack) {
        #[derive(serde::Deserialize, schemars::JsonSchema)]
        struct IdentityRequest {}
        #[derive(serde::Serialize, schemars::JsonSchema)]
        struct IdentityResponse {
            id: String,
        }
        stack.iii.register_function(
            "ide::configuration-id",
            iii_sdk::RegisterFunction::new(|_request: IdentityRequest| {
                Ok::<_, iii_sdk::errors::Error>(IdentityResponse {
                    id: "project-ide-custom".into(),
                })
            })
            .description("Test IDE configuration identity"),
        );
        crate::testkit::call(
            &stack.iii,
            "configuration::register",
            json!({
                "id": "project-ide-custom",
                "name": "IDE",
                "description": "test seed",
                "schema": { "type": "object" },
                "initial_value": { "untouched": "${PRESERVED_TEMPLATE}" },
            }),
        )
        .await
        .expect("register IDE configuration");
    }

    /// Persistent approvals update the addressed IDE entry while preserving sibling settings.
    #[tokio::test(flavor = "multi_thread")]
    async fn always_scope_grants_and_persists_configuration_best_effort() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_shell_configuration(&stack).await;
            seed_filesystem_access_record(&stack.iii, "/a/b").await;
            register_filesystem_grant_fake(&stack, false);

            handle(&stack.deps, grant_req(Some(AccessDuration::Always)))
                .await
                .unwrap();

            let calls = log_snapshot(&stack.harness_calls);
            assert!(
                calls
                    .iter()
                    .any(|c| c["__fn"] == json!("harness::filesystem::grant"))
            );
            let execute_call = calls
                .iter()
                .find(|c| c["action"] == json!("execute"))
                .expect("execute call");
            assert_eq!(execute_call["fs_scope"]["grants"], json!(["/a/b"]));

            let shell_cfg = crate::testkit::call(
                &stack.iii,
                "configuration::get",
                json!({ "id": "project-ide-custom", "raw": true }),
            )
            .await
            .unwrap();
            assert_eq!(
                shell_cfg["value"]["fs"]["host_roots"],
                json!(["/a/b"]),
                "always scope persists the root into the addressed IDE's fs.host_roots"
            );
            assert_eq!(
                shell_cfg["value"]["untouched"],
                json!("${PRESERVED_TEMPLATE}")
            );
        })
        .await;
    }

    /// Failed persistence does not revoke the approval already granted to this call.
    #[tokio::test(flavor = "multi_thread")]
    async fn always_scope_still_executes_when_configuration_persist_is_unavailable() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_filesystem_access_record(&stack.iii, "/a/b").await;
            register_filesystem_grant_fake(&stack, false);
            // No IDE identity function registered -> discovery fails ->
            // add_host_root fails -> logged, never blocks execute.

            let res = handle(&stack.deps, grant_req(Some(AccessDuration::Always)))
                .await
                .unwrap();
            assert!(res.resolved);

            let calls = log_snapshot(&stack.harness_calls);
            let execute_call = calls
                .iter()
                .find(|c| c["action"] == json!("execute"))
                .expect("execute call");
            assert_eq!(execute_call["fs_scope"]["grants"], json!(["/a/b"]));
        })
        .await;
    }

    async fn hold_in_namespace(iii: &iii_sdk::IIIClient, namespace: &str, implicit: &str) {
        let mut held = state_get(iii, PENDING_SCOPE, "s_1/c_1").await;
        held["namespace"] = json!(namespace);
        held["implicit_namespace"] = json!(implicit);
        state_set(iii, PENDING_SCOPE, "s_1/c_1", held).await;
    }

    /// Allow with the record's namespace echoed, as a namespace-aware surface sends it.
    fn echoed_grant_req(scope: AccessDuration, namespace: &str) -> ResolveRequest {
        ResolveRequest {
            namespace: Some(namespace.into()),
            ..grant_req(Some(scope))
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_session_filesystem_grant_for_a_call_in_another_namespace_lasts_one_call() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_filesystem_access_record(&stack.iii, "/a/b").await;
            hold_in_namespace(&stack.iii, "zz-a", "default").await;
            register_filesystem_grant_fake(&stack, false);

            let res = handle(
                &stack.deps,
                echoed_grant_req(AccessDuration::Session, "zz-a"),
            )
            .await
            .unwrap();
            assert!(res.resolved);

            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness.len(), 1, "only function::resolve, no grant call");
            assert_eq!(harness[0]["action"], json!("execute"));
            assert_eq!(harness[0]["fs_scope"]["grants"], json!(["/a/b"]));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_always_filesystem_grant_for_a_call_in_another_namespace_writes_no_host_root() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_shell_configuration(&stack).await;
            seed_filesystem_access_record(&stack.iii, "/a/b").await;
            hold_in_namespace(&stack.iii, "zz-a", "default").await;
            register_filesystem_grant_fake(&stack, false);

            let res = handle(
                &stack.deps,
                echoed_grant_req(AccessDuration::Always, "zz-a"),
            )
            .await
            .unwrap();
            assert!(res.resolved);

            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness.len(), 1, "only function::resolve, no grant call");
            assert_eq!(harness[0]["action"], json!("execute"));
            assert_eq!(harness[0]["fs_scope"]["grants"], json!(["/a/b"]));

            let shell_cfg = crate::testkit::call(
                &stack.iii,
                "configuration::get",
                json!({ "id": "project-ide-custom", "raw": true }),
            )
            .await
            .unwrap();
            assert!(
                shell_cfg["value"]["fs"]["host_roots"].is_null(),
                "{shell_cfg}"
            );
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_filesystem_grant_in_the_implicit_namespace_keeps_its_duration() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            register_filesystem_grant_fake(&stack, false);
            for scope in [AccessDuration::Session, AccessDuration::Always] {
                seed_filesystem_access_record(&stack.iii, "/a/b").await;
                hold_in_namespace(&stack.iii, "default", "default").await;
                handle(&stack.deps, echoed_grant_req(scope, "default"))
                    .await
                    .unwrap();
            }

            let calls = log_snapshot(&stack.harness_calls);
            let grants = calls
                .iter()
                .filter(|c| c["__fn"] == json!("harness::filesystem::grant"))
                .count();
            assert_eq!(grants, 2, "session and always both grant for the session");
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn deny_records_the_dir_and_defaults_a_filesystem_access_reason() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_filesystem_access_record(&stack.iii, "/a/b").await;

            let req = ResolveRequest {
                session_id: "s_1".into(),
                function_call_id: "c_1".into(),
                decision: ResolveDecision::Deny,
                reason: None,
                access_duration: None,
                namespace: None,
                pending_at: None,
            };
            handle(&stack.deps, req).await.unwrap();

            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness[0]["action"], json!("deliver"));
            assert_eq!(
                harness[0]["content"][0]["text"],
                json!("user denied filesystem access to /a/b")
            );
            assert_eq!(harness[0]["details"]["denied_by"], json!("user"));

            let denied = state_get(&stack.iii, filesystem_access_state::DENIED_SCOPE, "s_1").await;
            assert_eq!(denied, json!(["/a/b"]));
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn access_duration_on_a_plain_function_record_is_ignored() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            seed_record(&stack.iii).await;
            let req = ResolveRequest {
                session_id: "s_1".into(),
                function_call_id: "c_1".into(),
                decision: ResolveDecision::Allow,
                reason: None,
                access_duration: Some(AccessDuration::Always),
                namespace: None,
                pending_at: None,
            };
            handle(&stack.deps, req).await.unwrap();

            let harness = log_snapshot(&stack.harness_calls);
            assert_eq!(harness.len(), 1);
            assert_eq!(harness[0]["action"], json!("execute"));
            assert!(harness[0].get("fs_scope").is_none());
        })
        .await;
    }
}
