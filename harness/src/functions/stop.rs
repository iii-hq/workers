//! `harness::stop` — request cancellation of an in-flight turn (harness.md §
//! `harness::stop`). Sets the abort flag the next step observes and aborts an
//! in-flight stream via `router::abort`. The cascade to spawned children
//! layers on with sub-agents.

use futures_util::future::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::calling_chat::Sender;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::stack::boxed;
use crate::types::message::AgentMessage;

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct StopRequest {
    pub session_id: String,
    /// Omit to stop the current turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// For a stop that means no more turns: a session parked while observing has no
    /// turn to cancel, so also record the stop on it. Its observer's deadline then
    /// retires it without starting a turn, and the last one ends the session as
    /// cancelled; a delivery still notifies it. Omit to leave a parked session to
    /// end on its observer's next notification, its deadline included.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet_deadlines: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StopResponse {
    pub stopping: bool,
}

/// A stop no chat asked for.
pub async fn handle(deps: &Deps, req: StopRequest) -> Result<StopResponse, HarnessError> {
    handle_by(deps, req, deps.cancels.tick(None), None).await
}

/// The registered `harness::stop`: [`handle`], naming the chat whose agent
/// calls ([`crate::calling_chat`]) on every turn it stops.
pub async fn handle_call(deps: &Deps, req: StopRequest) -> Result<StopResponse, HarnessError> {
    // Before anything is awaited: what a person sends from here on is not what
    // was stopped.
    let asked_at = deps.cancels.tick(None);
    let by = crate::calling_chat::current(deps, Some(&req.session_id)).await;
    // Boxed: a stop's future is deep.
    boxed(|| handle_by(deps, req, asked_at, by.as_ref())).await
}

/// [`handle`] of a stop asked for at `asked_at`, a
/// [`crate::locks::TurnCancels::tick`], by the chat `by`.
pub(crate) async fn handle_by(
    deps: &Deps,
    req: StopRequest,
    asked_at: i64,
    by: Option<&Sender>,
) -> Result<StopResponse, HarnessError> {
    // First: a foreign session has no `TurnRecord`, so the checks below
    // would answer `stopping: false` and start the repair.
    match super::ext_turn::stop(deps, &req, asked_at, by).await {
        Ok(Some(answer)) => return Ok(answer),
        Ok(None) => {}
        Err(error) => {
            // The turn goes on: a stop noted for it is off.
            deps.cancels.forget_stop(&req.session_id, asked_at);
            return Err(error);
        }
    }
    let cfg = deps.cfg().await;
    if let Some(want) = &req.turn_id
        && crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, cfg.session_timeout_ms)
            .await?
            .is_none_or(|r| &r.turn_id != want)
    {
        return Ok(StopResponse { stopping: false });
    }
    deps.cancels.note_stop(&req.session_id, asked_at, by);
    let tree = match super::session_tree::collect(deps, &req.session_id).await {
        Ok(tree) if tree.complete || tree.sessions.is_empty() => tree,
        refused => {
            // The turn goes on, and so does what waits for its end.
            deps.cancels.forget_stop(&req.session_id, asked_at);
            let incomplete = || HarnessError::InvalidRequest("incomplete cancellation tree".into());
            return Err(refused.err().unwrap_or_else(incomplete));
        }
    };
    // A stopped tree waits on no child report. Drop them before any child is signalled:
    // a child that completes during the stop must find none, and a parked node must not
    // wait on a child that is itself parked. Lock-free, as a running turn holds its lock.
    let mut dropped = Vec::new();
    for node in &tree.sessions {
        let reports = crate::child_report::drop_own_reports(deps, &node.session_id).await;
        dropped.push((node.session_id.clone(), reports));
    }
    // Signal all descendants before waiting for a single busy session lock. A failed read
    // must not return early: the dropped reports' parents still need `close_parked`.
    let mut errors = Vec::new();
    let mut waits_left = std::collections::BTreeMap::new();
    let mut stopping = false;
    let mut asked = Vec::with_capacity(tree.sessions.len());
    for node in &tree.sessions {
        let mut asked_at = asked_at;
        deps.cancels.note_stop(&node.session_id, asked_at, by);
        // One that waits for its usage limit has no turn to stop. After the
        // note: a turn that is just ending into such a wait reads it.
        if let Err(error) = Box::pin(crate::limit_wait::stopped(deps, &node.session_id, None)).await
        {
            let error = format!("could not end the wait for the usage limit: {error}");
            waits_left.insert(node.session_id.clone(), error);
        }
        let read =
            crate::state::get_turn_unhydrated(&deps.iii, &node.session_id, cfg.session_timeout_ms)
                .await;
        let found = read.is_ok();
        match read {
            Ok(Some(record)) => {
                asked_at = deps.cancels.later_than(asked_at, record.written_at);
                if !record.status.is_terminal() && !record.began_after(asked_at) {
                    // For what is still on its way then. Not when the stop is about
                    // a compaction: what waits for that goes on.
                    if record.compacting.is_none() {
                        deps.expected_held.note(&node.session_id, &[], asked_at);
                    }
                    let first = first_stopper(&record, by);
                    deps.cancels.stop(&record.turn_id, asked_at, first);
                    // Said here: it may end, and the next one begin, before it
                    // is looked at again below.
                    stopping = true;
                }
            }
            Ok(None) => {}
            Err(error) => errors.push(error.to_string()),
        }
        asked.push((asked_at, found));
    }
    let session_ids: Vec<String> = tree.sessions.iter().map(|n| n.session_id.clone()).collect();
    let noted_at = asked_at;
    for (node, (asked_at, found)) in tree.sessions.into_iter().zip(asked) {
        // A sub-agent another harness runs (chat-harnesses H32): its worker
        // cancels the agent, and the Stop deadline ends the turn.
        if node.session_id != req.session_id {
            let foreign = StopRequest {
                session_id: node.session_id.clone(),
                turn_id: None,
                quiet_deadlines: req.quiet_deadlines,
            };
            match super::ext_turn::stop(deps, &foreign, noted_at, by).await {
                Ok(Some(answer)) => {
                    stopping |= answer.stopping;
                    // It ended the wait too, or the end of the turn it stops does.
                    waits_left.remove(&node.session_id);
                    continue;
                }
                Ok(None) => {}
                Err(error) => {
                    errors.push(error.to_string());
                    continue;
                }
            }
        }
        if !found
            && let Err(error) = crate::state::get_turn_unhydrated(
                &deps.iii,
                &node.session_id,
                cfg.session_timeout_ms,
            )
            .await
        {
            // Its turn can't be read now either: nothing of it is stopped.
            deps.cancels.forget_stop(&node.session_id, noted_at);
            errors.push(error.to_string());
            continue;
        }
        match stop_one_at(
            deps,
            StopRequest {
                session_id: node.session_id.clone(),
                turn_id: None,
                quiet_deadlines: req.quiet_deadlines,
            },
            asked_at,
            by,
        )
        .await
        {
            Ok(outcome) => {
                stopping |= outcome.stopping;
                if waits_left.contains_key(&node.session_id)
                    && ends_wait(deps, &node.session_id, outcome.stopping).await
                {
                    waits_left.remove(&node.session_id);
                }
                // The abort is persisted; only deletion needs confirmation.
                for reason in outcome.unconfirmed {
                    tracing::warn!(session_id = %node.session_id, %reason, "stop not confirmed");
                }
            }
            Err(error) => errors.push(error.to_string()),
        }
    }
    for (session_id, reports) in &dropped {
        crate::child_report::close_parked(deps, session_id, reports).await;
    }
    kill_session_jobs(deps, session_ids).await;
    errors.extend(waits_left.into_values());
    if !errors.is_empty() {
        return Err(HarnessError::Dependency(errors.join("; ")));
    }
    Ok(StopResponse { stopping })
}

/// Once more for a wait for the usage limit that a stop could not end at first.
/// A turn it stops ends the wait too, as long as its end is still to come: one
/// that was just ending may have noted the wait before it saw the stop.
async fn ends_wait(deps: &Deps, session_id: &str, stopping: bool) -> bool {
    if Box::pin(crate::limit_wait::stopped(deps, session_id, None))
        .await
        .is_ok()
    {
        return true;
    }
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout_ms).await;
    stopping && matches!(turn, Ok(Some(turn)) if !turn.status.is_terminal())
}

/// Background jobs (`shell::exec_bg`) outlive the turn that started them, and
/// idle or parked members are exactly the ones waiting on one, so reap the
/// whole tree's jobs here rather than in `stop_one`. Best effort, like
/// `router::abort`: the stop is already persisted, and the shell worker may
/// not be deployed.
// ponytail: an exec_bg dispatch already in flight when the stop lands can
// register its job after this sweep (MOT-3682 territory); wait on the
// session's dispatch witnesses first if that leak shows up.
async fn kill_session_jobs(deps: &Deps, session_ids: Vec<String>) {
    if session_ids.is_empty() {
        return;
    }
    let payload = serde_json::json!({ "session_ids": session_ids });
    // A job started with `namespace` runs under that namespace's shell. The
    // kill id is internal (never listed), so the exec_bg rows name the shells.
    // shortcut: a shell that no longer lists exec_bg at stop time is not swept.
    let own = crate::clients::engine::resolve_namespace(KILL_SESSION_JOBS, None);
    let others: std::collections::BTreeSet<String> = deps
        .functions()
        .await
        .functions
        .iter()
        .filter(|f| f.function_id == "shell::exec_bg" && f.namespace != own)
        .map(|f| f.namespace.clone())
        .collect();
    let sweeps = std::iter::once(None)
        .chain(others.into_iter().map(Some))
        .map(|namespace| kill_jobs_in(deps, namespace, payload.clone()));
    futures_util::future::join_all(sweeps).await;
}

async fn kill_jobs_in(deps: &Deps, namespace: Option<String>, payload: serde_json::Value) {
    let request: iii_sdk::protocol::CallRequestWithMetadata = iii_sdk::protocol::CallRequest {
        function_id: KILL_SESSION_JOBS.into(),
        payload,
        action: None,
        timeout_ms: Some(KILL_SESSION_JOBS_TIMEOUT_MS),
    }
    .into();
    let request = match &namespace {
        Some(ns) => request.namespace(ns.clone()),
        None => request,
    };
    if let Err(error) = deps.iii.call(request).await {
        tracing::warn!(%error, ?namespace, "shell::kill-session-jobs failed");
    }
}

pub(crate) const KILL_SESSION_JOBS: &str = "shell::kill-session-jobs";

/// The kill only flags jobs and notifies their drain tasks; it never waits on
/// process exit, so a slow answer means the shell worker is unhealthy.
const KILL_SESSION_JOBS_TIMEOUT_MS: u64 = 5_000;

/// What stopping one session established. `harness::stop` reports only
/// `stopping`; deletion additionally fails closed on any `unconfirmed` reason.
#[derive(Debug, Default)]
pub(crate) struct StopOutcome {
    /// A matching non-terminal turn, or a finished one still promising a
    /// continuation, was found and its stop accepted.
    pub stopping: bool,
    /// Why the stop could not be confirmed (router abort failure, unknown
    /// external pending work). The abort flag is persisted regardless.
    pub unconfirmed: Vec<String>,
}

pub(crate) async fn stop_one(deps: &Deps, req: StopRequest) -> Result<StopOutcome, HarnessError> {
    stop_one_at(deps, req, deps.cancels.tick(None), None).await
}

pub(crate) async fn stop_one_at(
    deps: &Deps,
    req: StopRequest,
    asked_at: i64,
    by: Option<&Sender>,
) -> Result<StopOutcome, HarnessError> {
    let cfg = deps.cfg().await;

    // Lock-free pre-read: discover the in-flight stream + spawned children and
    // fast-out for a missing/mismatched/terminal turn. This drives the prompt,
    // lock-free part of cancellation (child cascade + router::abort) so
    // generation is interrupted immediately, even while the running step holds
    // the per-session lock across in-flight function execution. The authoritative
    // abort write happens under the lock below.
    //
    // Nothing to stop (no record, or a terminal one): the store may still say
    // `working` — a terminal projection lost while the session-manager was
    // down, or a state store that dropped the record. Re-derive it in the
    // background so the click repairs what it found instead of silently
    // doing nothing.
    let Some(record) =
        crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, cfg.session_timeout_ms)
            .await?
    else {
        crate::session_status::spawn_reconcile(deps, &req.session_id);
        return Ok(StopOutcome {
            stopping: deps.compactions.stop(&req.session_id),
            ..Default::default()
        });
    };
    if let Some(tid) = &req.turn_id
        && &record.turn_id != tid
    {
        return Ok(StopOutcome::default());
    }
    let asked_at = deps.cancels.later_than(asked_at, record.written_at);
    if !record.status.is_terminal() && record.began_after(asked_at) {
        return Ok(StopOutcome::default());
    }
    if record.status.is_terminal() {
        let turn_id = record.turn_id.clone();
        let continues = record.continues;
        // Of one the queue waits for, below: what waits is held first.
        let compacting = !continues && deps.compactions.stop(&req.session_id);
        // A Stop already abandoned this turn's end-of-turn compaction (D158):
        // that stopped the compaction only, and the messages queued during
        // it keep their continuation. The turn it seeds finds this stop, when
        // it is one more, and starts stopped.
        // Neither does this stop reach a message a person sent after it.
        if continues && keeps_what_follows(&record, asked_at) {
            crate::session_status::spawn_project(deps, record);
            return Ok(StopOutcome {
                stopping: true,
                ..Default::default()
            });
        }
        crate::session_status::spawn_project(deps, record);
        if req.quiet_deadlines || continues {
            let guard = deps.locks.guard(&req.session_id).await;
            match crate::state::get_turn_unhydrated(
                &deps.iii,
                &req.session_id,
                cfg.session_timeout_ms,
            )
            .await?
            {
                Some(mut record) if record.turn_id == turn_id && record.status.is_terminal() => {
                    if waits_for_compaction(&record) {
                        stop_compaction(deps, record, asked_at, by, req.quiet_deadlines).await?;
                        return Ok(StopOutcome {
                            stopping: true,
                            ..Default::default()
                        });
                    }
                    if record.continues {
                        cancel_continuation(deps, &mut record, by, cfg.session_timeout_ms).await?;
                        return Ok(StopOutcome {
                            stopping: true,
                            ..Default::default()
                        });
                    }
                    if req.quiet_deadlines {
                        flag_parked_turn(deps, &mut record, by, cfg.session_timeout_ms).await?;
                    }
                }
                // The finalize kept the lock through its reseed: the turn it seeded
                // is the one this stop came for.
                Some(next) if continues && !next.status.is_terminal() => {
                    drop(guard);
                    let req = StopRequest {
                        turn_id: Some(next.turn_id),
                        ..req
                    };
                    return boxed(|| stop_one_at(deps, req, asked_at, by)).await;
                }
                _ => {}
            }
        }
        // No turn runs, but a message can wait for a question to settle: not after a Stop.
        crate::held_queue::hold_session(deps, &req.session_id, asked_at).await?;
        return Ok(StopOutcome {
            stopping: compacting,
            ..Default::default()
        });
    }
    // Pin the turn we observed so the write under the lock can't land on a newer
    // turn that started in between (matters when `turn_id` was omitted).
    let target_turn = record.turn_id.clone();
    // Only compacting at its end (D158): the reply is final, and this stop
    // stops the compaction only.
    let compacting = record.compacting.is_some();

    // In-process cancel signal, fired lock-free BEFORE anything that awaits:
    // it cuts the in-flight `router.chat` await (backstop when router::abort
    // is a no-op) and is observed between function executions, where the durable
    // flag write below is blocked on the session lock.
    deps.cancels
        .stop(&target_turn, asked_at, first_stopper(&record, by));

    // Prompt stream interruption (lock-free): aborting a stale or already
    // finished request_id is a harmless no-op, so the pre-read id is safe to
    // use without the lock. Best effort, as before deletion existed: a router
    // failure must never skip the durable abort write below. Deletion reads
    // the recorded failure and fails closed.
    let mut outcome = StopOutcome::default();
    if let Some(request_id) = &record.stream_request_id
        && let Err(error) = deps
            .iii
            .call(iii_sdk::protocol::CallRequest {
                function_id: "router::abort".into(),
                payload: serde_json::json!({"request_id": request_id}),
                action: None,
                timeout_ms: Some(cfg.session_timeout_ms),
            })
            .await
    {
        tracing::warn!(request_id, %error, "router::abort failed");
        outcome
            .unconfirmed
            .push(format!("router::abort {request_id}: {error}"));
    }

    // Authoritative abort write UNDER the per-session lock (see locks.rs): the
    // running step persists the whole turn record from a stale in-memory copy
    // at several points, so a lock-free write here would be clobbered. Taking
    // the lock — as `harness::function::resolve` and the pending sweep already
    // do — serializes this read-modify-write with the step and closes the race.
    // Re-read inside the lock so the flag is set on the freshest record rather
    // than reverting the step's other updates.
    let _guard = deps.locks.guard(&req.session_id).await;
    let Some(mut record) =
        crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, cfg.session_timeout_ms)
            .await?
    else {
        return Ok(StopOutcome::default());
    };
    if record.turn_id != target_turn {
        // A newer turn started between the pre-read and the lock — don't flag it.
        // When this stop came for a compacting turn, the compaction it
        // abandoned was the stop, and the newer turn runs a queued message.
        return Ok(StopOutcome {
            stopping: compacting,
            ..Default::default()
        });
    }
    outcome.stopping = true;
    if record.status.is_terminal() {
        // The in-process cancel signal and router abort above can finalize the
        // turn before this handler reacquires the session lock. The stop was
        // accepted against the matching non-terminal pre-read; report that
        // acceptance even though the durable abort bit can no longer be set. A
        // finalize whose reseed and settle both failed left its promised turn
        // stored: take it back, or the orphan redrive seeds it after this stop.
        if record.continues {
            // Unless the stop abandoned the turn's compaction, or a person
            // wrote after it: their messages keep their continuation.
            if keeps_what_follows(&record, asked_at) {
                return Ok(outcome);
            }
            if waits_for_compaction(&record) {
                stop_compaction(deps, record, asked_at, by, req.quiet_deadlines).await?;
            } else {
                cancel_continuation(deps, &mut record, by, cfg.session_timeout_ms).await?;
            }
        } else if req.quiet_deadlines {
            flag_parked_turn(deps, &mut record, by, cfg.session_timeout_ms).await?;
        }
        return Ok(outcome);
    }
    // Not `by`: an earlier stop may still wait for the lock behind this one.
    let first = deps.cancels.stopped_by(&target_turn);
    record.stopped_by = first_stopper(&record, first.as_ref()).cloned();
    record.abort = true;
    record.stopped_at = record.stopped_at.max(Some(asked_at));
    record.updated_at = AgentMessage::now_ms();
    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;

    // A parked approval has no queued step to observe abort. Finalize it
    // under the same lock. Unknown external pending work cannot be confirmed
    // cancelled: keep the persisted abort and the "stopping" ack (the
    // behaviour of `harness::stop` before deletion), and report it so
    // deletion fails closed instead of treating the turn as stopped.
    if record.status == crate::types::turn::TurnStatus::AwaitingFunctions {
        if has_unconfirmed_external_pending(&record) {
            outcome
                .unconfirmed
                .push("pending external function call has no confirmed cancellation".into());
        } else {
            crate::turn_loop::finalize_cancelled(
                deps,
                &deps.session().await,
                &mut record,
                "cancelled by user",
            )
            .await?;
            deps.deletion_changed.notify_waiters();
            return Ok(outcome);
        }
    }

    // "stopping" ack on the existing phase-reason channel (status stays
    // "working" — same semantics as "waiting for <model>"). UNDER the lock and
    // after the terminal re-check: every finalizer emits its own set_status
    // while holding this lock, so a lock-free ack here could land AFTER a
    // concurrent finalize's "done" and leave the session stuck on "working".
    let session = deps.session().await;
    let _ = session
        .set_status(&req.session_id, "working", Some("stopping"))
        .await;

    // The abort bit is only observed by the next step. When no step for this
    // turn executes here, its step may never have been enqueued (an orphaned
    // turn): re-enqueue it so the stop finalizes the turn. A duplicate of a
    // step that is merely queued is acked as stale.
    if let Err(e) = crate::inflight::redrive_if_idle(deps, &record).await {
        tracing::warn!(
            session_id = %req.session_id,
            turn_id = %record.turn_id,
            error = %e,
            "could not enqueue a step to observe the stop; the orphan sweep will retry"
        );
        // Harmless for `harness::stop` (the sweep retries); deletion cannot
        // wait for a turn that has no step to observe the abort.
        outcome
            .unconfirmed
            .push(format!("could not enqueue a step to observe the stop: {e}"));
    }

    Ok(outcome)
}

/// Who stopped `record`'s turn, once `by` stops it: whoever did first, also
/// when that was a person or nobody known.
fn first_stopper<'a>(
    record: &'a crate::types::turn::TurnRecord,
    by: Option<&'a Sender>,
) -> Option<&'a Sender> {
    let stopped = record.abort || record.status == crate::types::turn::TurnStatus::Cancelled;
    if stopped {
        record.stopped_by.as_ref()
    } else {
        by
    }
}

/// Set `abort` on a parked session's ended turn, which no step will ever read, for
/// the observer's expiry to find. The next turn starts a new record, so a person's next
/// send undoes it. The caller holds the session lock and read `record` under it.
async fn flag_parked_turn(
    deps: &Deps,
    record: &mut crate::types::turn::TurnRecord,
    by: Option<&Sender>,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    if !record.abort && crate::bindings::session_observing(deps, record).await {
        record.stopped_by = first_stopper(record, by).cloned();
        record.abort = true;
        crate::state::put_turn(&deps.iii, record, timeout_ms).await?;
    }
    Ok(())
}

/// Take back the turn a finished one still promises: the stop reached the session
/// before the reseed, so the drained message waits in the transcript for the next
/// send. The exchange ends as cancelled, now or when its last observer goes. The caller
/// holds the session lock and read `record` under it.
pub(crate) async fn cancel_continuation(
    deps: &Deps,
    record: &mut crate::types::turn::TurnRecord,
    by: Option<&Sender>,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    if std::mem::take(&mut record.queue_next) {
        crate::stands_alone::hold_next(deps, &record.session_id).await?;
    }
    record.continues = false;
    record.stopped_by = first_stopper(record, by).cloned();
    record.abort = true;
    record.owes_completion = true;
    // Written before the exchange ends: the orphan redrive would reseed a
    // stored `continues` after the stop's terminal completion.
    let ended = async {
        crate::state::put_turn(&deps.iii, record, timeout_ms).await?;
        crate::turn_loop::end_stopped_exchange(deps, record).await
    }
    .await;
    if ended.is_err() {
        // Whichever write landed, the stored record still awaits a step.
        crate::inflight::suspect_unenqueued(&record.session_id, &record.turn_id, record.step);
    }
    ended.map(|_| ())
}

/// Whether a stop asked for at `asked_at` leaves what follows the ended turn `record`
/// alone: the person wrote it since, or a stop before ended only the compaction at the
/// turn's end. Not once the queue goes on after that one, with a `/compact` say.
fn keeps_what_follows(record: &crate::types::turn::TurnRecord, asked_at: i64) -> bool {
    (record.compaction_stopped && !record.queue_next) || record.written_since(asked_at)
}

/// Whether the queue behind the ended turn `record` waits for a `/compact`.
fn waits_for_compaction(record: &crate::types::turn::TurnRecord) -> bool {
    record.continues && record.queue_next && record.compacting.is_some()
}

/// A stop while the queue behind the ended turn `record` waits for a `/compact`: it ends
/// that one and holds what waited then. The turn had its answer and stays as it is, and
/// what the person wrote after the stop goes on. The caller holds the session lock.
fn stop_compaction<'a>(
    deps: &'a Deps,
    mut record: crate::types::turn::TurnRecord,
    asked_at: i64,
    by: Option<&'a Sender>,
    quiet_deadlines: bool,
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(async move {
        if quiet_deadlines {
            let timeout = deps.cfg().await.session_timeout_ms;
            flag_parked_turn(deps, &mut record, by, timeout).await?;
        }
        let session_id = record.session_id.as_str();
        crate::held_queue::hold_all(deps, session_id, asked_at).await?;
        // The one that runs goes on with the queue when it is through, after this stop.
        if !deps.compactions.stop(session_id) {
            crate::turn_loop::alone::go_on_after_compaction(deps, session_id).await?;
        }
        Ok(())
    })
}

/// A pending call that is neither a hook hold nor a legacy child spawn: an
/// external resolver owns it, and nothing here can confirm it stopped.
pub(crate) fn has_unconfirmed_external_pending(record: &crate::types::turn::TurnRecord) -> bool {
    record.calls.values().any(|call| {
        call.state == crate::types::turn::CallState::Pending
            && call.held_by.is_none()
            && call.child_session_id.is_none()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a `/compact` in the queue taken back by the Stop that only ended the automatic
    // compaction before it, or one that no later Stop takes back.
    #[test]
    fn the_stop_of_an_automatic_compaction_leaves_the_command_behind_it() {
        let mut record = crate::types::turn::tests::record();
        record.compaction_stopped = true;
        record.queue_next = true;
        record.written_at = Some(5);
        assert!(keeps_what_follows(&record, 5));
        assert!(!keeps_what_follows(&record, 6));

        // An ordinary message queued during it is not what a later one is about.
        record.queue_next = false;
        assert!(keeps_what_follows(&record, 6));
    }
}
