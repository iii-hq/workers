//! Deferred calls (harness.md, deferred calls): a pending call parks the
//! turn — an approval/hook hold, or a legacy pre-fire-and-forget child spawn.
//! `harness::function::resolve` settles it (delivering a result or releasing a
//! hook-held call) and resumes the parked turn; a cron sweep expires
//! stragglers so a lost legacy child or abandoned approval can never park a
//! turn forever. New spawns never park (see `crate::subagent`); the
//! parent-resolve path below survives only so turns parked before the
//! fire-and-forget deploy still resolve.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::function_resolve::{FunctionResolveRequest, FunctionResolveResponse};
use crate::ids;
use crate::subagent::day_count::{self, Admitted};
use crate::types::content::ContentBlock;
use crate::types::message::{AgentMessage, FunctionResultMessage, FunctionResultRoleTag};
use crate::types::turn::{CallCheckpoint, CallState, FunctionContractLedgerEntry, TurnStatus};

fn apply_deferred_contract_updates_after_append(
    ledger: &mut BTreeMap<String, FunctionContractLedgerEntry>,
    call_id: &str,
    updates: Vec<(String, FunctionContractLedgerEntry)>,
) {
    crate::call::apply_contract_updates_after_append(ledger, call_id, updates);
}

/// Whether the person's answer still finds the held call: its turn goes on and
/// the call has no result. One not on the record yet is being held right now.
pub(crate) async fn waits(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    call_id: &str,
) -> Result<bool, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    Ok(turn.is_some_and(|turn| {
        turn.turn_id == turn_id
            && !turn.status.is_terminal()
            && turn
                .calls
                .get(call_id)
                .is_none_or(|call| call.state == CallState::Pending)
    }))
}

/// The error of a held call the person said no to.
pub(crate) const DENIED: &str = "denied_by_person";

/// Let a held call run, or end it with `refusal`, an error and what the agent
/// reads. In a task of its own: a command may take minutes. `by_card`: as in
/// the request.
pub(crate) fn decide(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    call_id: &str,
    refusal: Option<(&str, &str)>,
    by_card: bool,
) {
    let mut request = FunctionResolveRequest {
        session_id: session_id.into(),
        turn_id: turn_id.into(),
        function_call_id: call_id.into(),
        action: Some("execute".into()),
        by_card,
        ..FunctionResolveRequest::default()
    };
    if let Some((error, message)) = refusal {
        request.action = Some("deliver".into());
        request.content = Some(vec![ContentBlock::text(message)]);
        request.is_error = Some(true);
        request.details = Some(json!({ "error": error, "message": message }));
    }
    let deps = deps.clone();
    tokio::spawn(async move {
        let session_id = request.session_id.clone();
        if let Err(error) = resolve(&deps, request).await {
            tracing::error!(session_id, %error, "a call the person decided on could not go on");
        }
    });
}

/// End the spawns that were let go in a parked turn and left there: the harness
/// died before their results were stored, or storing them failed. None is run
/// again.
pub(crate) fn end_interrupted(deps: &Deps, session_id: &str, turn_id: &str) {
    let deps = deps.clone();
    let (session_id, turn_id) = (session_id.to_string(), turn_id.to_string());
    tokio::spawn(async move {
        if let Err(error) = settle_interrupted(&deps, &session_id, &turn_id).await {
            tracing::warn!(session_id, %error, "a spawn that was interrupted still holds up its turn");
        }
    });
}

/// Whether a spawn was let go and has no result yet.
pub(crate) fn is_let_go(call: &CallCheckpoint) -> bool {
    call.state == CallState::Dispatched
        && call.function_id.as_deref() == Some(crate::functions::SPAWN_ID)
}

async fn settle_interrupted(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
) -> Result<(), HarnessError> {
    // A release holds this lock until the result is stored.
    let _guard = deps.locks.guard(session_id).await;
    if crate::functions::delete_session_tree::guard_owner(deps, session_id)
        .await?
        .is_some()
    {
        return Ok(());
    }
    let cfg = deps.cfg().await;
    let turn = crate::state::get_turn(&deps.iii, session_id, cfg.session_timeout_ms).await?;
    let Some(mut record) =
        turn.filter(|turn| turn.turn_id == turn_id && turn.status == TurnStatus::AwaitingFunctions)
    else {
        return Ok(());
    };
    let left = record.calls.iter().filter(|(_, call)| is_let_go(call));
    let left: Vec<String> = left.map(|(id, _)| id.clone()).collect();
    if left.is_empty() {
        return Ok(());
    }
    let session = deps.session().await;
    let origin = json!({ "turn_id": turn_id });
    // All of them before the turn goes on: it is parked no more after that.
    for call_id in left {
        let data = crate::turn_loop::interrupted_result();
        let entry_id = ids::function_result_entry_id(turn_id, &call_id);
        let message = AgentMessage::FunctionResult(FunctionResultMessage {
            role: FunctionResultRoleTag::FunctionResult,
            function_call_id: call_id.clone(),
            function_id: crate::functions::SPAWN_ID.into(),
            content: data.content,
            details: data.details,
            is_error: data.is_error,
            timestamp: AgentMessage::now_ms(),
        });
        // A result that was stored before the turn could be stays: it has this id.
        session
            .append(session_id, &message, Some(&entry_id), None, Some(&origin))
            .await?;
        apply_deferred_contract_updates_after_append(
            &mut record.function_contract_ledger,
            &call_id,
            Vec::new(),
        );
        if let Some(cp) = record.calls.get_mut(&call_id) {
            cp.state = CallState::Done;
            cp.entry_id = Some(entry_id);
            cp.held_by = None;
        }
    }
    persist_and_maybe_resume(deps, &cfg, &mut record).await?;
    Ok(())
}

/// Settle a pending call and resume the parked turn.
pub async fn resolve(
    deps: &Deps,
    req: FunctionResolveRequest,
) -> Result<FunctionResolveResponse, HarnessError> {
    let _guard = deps.locks.guard(&req.session_id).await;
    let cfg = deps.cfg().await;
    let session = deps.session().await;
    if crate::functions::delete_session_tree::guard_owner(deps, &req.session_id)
        .await?
        .is_some()
    {
        return settle_tombstoned(deps, &req).await;
    }

    let Some(mut record) =
        crate::state::get_turn(&deps.iii, &req.session_id, cfg.session_timeout_ms).await?
    else {
        return Ok(not_resolved());
    };
    if record.turn_id != req.turn_id || record.status.is_terminal() {
        return Ok(not_resolved());
    }
    let Some(checkpoint) = record.calls.get(&req.function_call_id).cloned() else {
        return Ok(not_resolved());
    };
    if checkpoint.state != CallState::Pending {
        // Already delivered / unknown — duplicate resolves are no-ops.
        return Ok(not_resolved());
    }
    if req.checked_holder.is_some() && req.checked_holder != checkpoint.held_by {
        // Their first release went through, and a later hook holds the call now.
        return Ok(not_resolved());
    }

    let action = req.action.as_deref().unwrap_or("deliver");
    match action {
        "deliver" => {
            let function_id = checkpoint.function_id.clone().unwrap_or_default();
            let entry_id = ids::function_result_entry_id(&record.turn_id, &req.function_call_id);
            // The resolver's payload comes straight off the wire and bypasses
            // `normalized_result`, so it gets the same capture-time cap.
            let mut delivered = crate::call::cap_result(
                crate::call::ResultData {
                    content: req
                        .content
                        .clone()
                        .unwrap_or_else(|| vec![ContentBlock::text("")]),
                    is_error: req.is_error.unwrap_or(false),
                    details: req.details.clone().unwrap_or(Value::Null),
                },
                cfg.max_result_bytes,
            );
            // The resolver (e.g. an approver's denial) saw the repaired
            // arguments (MOT-4847): record and note the repair.
            let mut origin = serde_json::Map::new();
            origin.insert("turn_id".into(), json!(record.turn_id));
            if let Some(changes) = checkpoint.reconciled.as_deref() {
                crate::reconcile::note_result(&mut delivered, &mut origin, changes, &function_id);
            }
            let delivered = crate::side_chat::consult::mask::result(&record, delivered);
            let message = AgentMessage::FunctionResult(FunctionResultMessage {
                role: FunctionResultRoleTag::FunctionResult,
                function_call_id: req.function_call_id.clone(),
                function_id,
                content: delivered.content,
                details: delivered.details,
                is_error: delivered.is_error,
                timestamp: AgentMessage::now_ms(),
            });
            // Idempotent on the deterministic entry id.
            session
                .append(
                    &record.session_id,
                    &message,
                    Some(&entry_id),
                    None,
                    Some(&Value::Object(origin)),
                )
                .await?;
            apply_deferred_contract_updates_after_append(
                &mut record.function_contract_ledger,
                &req.function_call_id,
                Vec::new(),
            );

            if let Some(cp) = record.calls.get_mut(&req.function_call_id) {
                cp.state = CallState::Done;
                cp.entry_id = Some(entry_id);
            }

            let turn_resumed = persist_and_maybe_resume(deps, &cfg, &mut record).await?;
            Ok(FunctionResolveResponse {
                resolved: true,
                turn_resumed,
            })
        }
        "execute" => {
            // `execute` releases a `pre_call` hook-held call: resume the
            // pre_call chain AFTER the holding hook (earlier hooks and the
            // holder's own decision already ran — harness.md §
            // `function::resolve`), invoke the target, run the post_call
            // chain, append the result, and resume the turn.
            let Some(held_by) = checkpoint.held_by.clone() else {
                return Ok(not_resolved());
            };
            if held_by == crate::limits::HOLDER && !req.by_card {
                return Ok(not_resolved());
            }
            // approval-gate sends `fs_scope`, empty or not, only with the answer to a
            // folder request, and its folder watch holds the calls that wait for one.
            if held_by == crate::hooks::APPROVAL_GATE_ID && req.fs_scope.is_some() {
                return Ok(not_resolved());
            }
            let function_id = checkpoint.function_id.clone().unwrap_or_default();
            let namespace = crate::clients::engine::resolve_namespace(
                &function_id,
                checkpoint.namespace.as_deref(),
            );
            let implicit = crate::clients::engine::resolve_namespace(&function_id, None);
            // A bound approval gate too old to show a namespace could release a
            // call in another one unseen: refuse it before any hook or dispatch.
            let gate = if namespace != implicit && deps.hooks.approval_gate_bound() {
                Some(deps.engine().await.approval_gate_calls_namespaces().await)
            } else {
                None
            };
            if let Some(data) =
                crate::call::old_gate_refusal(&function_id, &namespace, &implicit, gate)
            {
                let entry_id =
                    ids::function_result_entry_id(&record.turn_id, &req.function_call_id);
                let data = crate::side_chat::consult::mask::result(&record, data);
                let message = AgentMessage::FunctionResult(FunctionResultMessage {
                    role: FunctionResultRoleTag::FunctionResult,
                    function_call_id: req.function_call_id.clone(),
                    function_id,
                    content: data.content,
                    details: data.details,
                    is_error: data.is_error,
                    timestamp: AgentMessage::now_ms(),
                });
                let origin = json!({ "turn_id": record.turn_id });
                session
                    .append(
                        &record.session_id,
                        &message,
                        Some(&entry_id),
                        None,
                        Some(&origin),
                    )
                    .await?;
                apply_deferred_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &req.function_call_id,
                    Vec::new(),
                );
                if let Some(cp) = record.calls.get_mut(&req.function_call_id) {
                    cp.state = CallState::Done;
                    cp.entry_id = Some(entry_id);
                }
                let turn_resumed = persist_and_maybe_resume(deps, &cfg, &mut record).await?;
                return Ok(FunctionResolveResponse {
                    resolved: true,
                    turn_resumed,
                });
            }
            // The checkpoint carries the arguments as mutated by the chain up
            // to the hold (issue #506); transcript recovery — the model's
            // ORIGINAL arguments — is only the fallback for records written
            // before held arguments were persisted.
            let arguments = match checkpoint.held_arguments.clone() {
                Some(args) => args,
                None => find_call_arguments(deps, &record, &req.function_call_id)
                    .await
                    .unwrap_or(Value::Null),
            };
            // The wrapper's description lives only in the transcript.
            let description = find_call_description(deps, &record, &req.function_call_id).await;
            // What came to be refused since the hold does not run, whatever
            // the person answered.
            let released = crate::limits::release(
                deps,
                &record,
                &held_by,
                &req.function_call_id,
                &function_id,
                &namespace,
                arguments,
                description.as_deref(),
            )
            .await;
            let (arguments, pre_annotations) = match released {
                crate::hooks::runner::PreCallOutcome::Continue {
                    arguments,
                    annotations,
                } => (arguments, annotations),
                crate::hooks::runner::PreCallOutcome::Deny(reason) => {
                    let mut data = crate::call::ResultData {
                        content: vec![ContentBlock::text(reason.clone())],
                        is_error: true,
                        details: json!({ "error": "hook_denied", "message": reason }),
                    };
                    // The hook judged the repaired arguments: say so.
                    let mut origin = serde_json::Map::new();
                    origin.insert("turn_id".into(), json!(record.turn_id));
                    if let Some(changes) = checkpoint.reconciled.as_deref() {
                        crate::reconcile::note_result(
                            &mut data,
                            &mut origin,
                            changes,
                            &function_id,
                        );
                    }
                    let entry_id =
                        ids::function_result_entry_id(&record.turn_id, &req.function_call_id);
                    let data = crate::side_chat::consult::mask::result(&record, data);
                    let message = AgentMessage::FunctionResult(FunctionResultMessage {
                        role: FunctionResultRoleTag::FunctionResult,
                        function_call_id: req.function_call_id.clone(),
                        function_id,
                        content: data.content,
                        details: data.details,
                        is_error: data.is_error,
                        timestamp: AgentMessage::now_ms(),
                    });
                    session
                        .append(
                            &record.session_id,
                            &message,
                            Some(&entry_id),
                            None,
                            Some(&Value::Object(origin)),
                        )
                        .await?;
                    apply_deferred_contract_updates_after_append(
                        &mut record.function_contract_ledger,
                        &req.function_call_id,
                        Vec::new(),
                    );
                    if let Some(cp) = record.calls.get_mut(&req.function_call_id) {
                        cp.state = CallState::Done;
                        cp.entry_id = Some(entry_id);
                    }
                    let turn_resumed = persist_and_maybe_resume(deps, &cfg, &mut record).await?;
                    return Ok(FunctionResolveResponse {
                        resolved: true,
                        turn_resumed,
                    });
                }
                crate::hooks::runner::PreCallOutcome::Hold {
                    held_by,
                    arguments,
                    annotations: _,
                } => {
                    // A later hook held the released call: re-park under the
                    // new holder, keeping the chain's mutations so far.
                    if let Some(cp) = record.calls.get_mut(&req.function_call_id) {
                        cp.held_by = Some(held_by);
                        cp.held_arguments = Some(arguments);
                        cp.pending_at = Some(AgentMessage::now_ms());
                    }
                    record.status = TurnStatus::AwaitingFunctions;
                    record.updated_at = AgentMessage::now_ms();
                    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                    return Ok(FunctionResolveResponse {
                        resolved: true,
                        turn_resumed: false,
                    });
                }
            };
            // An approved spawn releases through the SAME guarded path as the
            // turn loop — depth/fan-out guards, policy subsetting, ParentLink
            // — never the generic dispatcher (which would seed a parentless,
            // unguarded child). Fire-and-forget: the result is the child ids;
            // post_call is skipped, mirroring the loop's spawn branch. One
            // approved for another namespace takes the generic path, which
            // refuses it (`observe::invoke`).
            if function_id == crate::functions::SPAWN_ID && namespace == implicit {
                let call_id = &req.function_call_id;
                let admitted = Box::pin(day_count::admit(
                    deps,
                    &record,
                    call_id,
                    &arguments,
                    Some(&held_by),
                ))
                .await;
                // What becomes of the call is persisted BEFORE it happens.
                // Held: an answer to its card has to find the hold.
                // Dispatched (as the non-spawn path below): a crash or
                // redelivered resolve between a successful spawn and the Done
                // persist would otherwise still see Pending and seed a SECOND
                // child for the same call.
                if let (Ok(admitted), Some(cp)) = (&admitted, record.calls.get_mut(call_id)) {
                    match admitted {
                        Admitted::Goes(_) => cp.state = CallState::Dispatched,
                        Admitted::Held(held) => {
                            cp.held_by = Some(held.by.into());
                            cp.held_arguments = Some(arguments.clone());
                            cp.pending_at = Some(AgentMessage::now_ms());
                            record.status = TurnStatus::AwaitingFunctions;
                            record.updated_at = AgentMessage::now_ms();
                        }
                    }
                    let stored =
                        crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await;
                    if let Err(error) = stored {
                        // One that waited in the count before has its hold
                        // stored: what it got there, the person's yes too,
                        // stays, and the sweep runs it again.
                        if !day_count::holds(&held_by) {
                            Box::pin(day_count::forget(deps, &record, call_id)).await;
                        }
                        return Err(error);
                    }
                }
                let started = match admitted {
                    Ok(Admitted::Goes(goes)) => {
                        Box::pin(day_count::start(deps, &record, call_id, &arguments, goes)).await
                    }
                    Ok(Admitted::Held(held)) => {
                        Box::pin(day_count::ask(deps, held)).await;
                        return Ok(FunctionResolveResponse {
                            resolved: true,
                            turn_resumed: false,
                        });
                    }
                    Err(data) => Err(data),
                };
                let (mut data, child) = match started {
                    Ok(child) => (crate::subagent::spawned_result(&child), Some(child)),
                    Err(data) => (data, None),
                };
                let mut origin = serde_json::Map::new();
                origin.insert("turn_id".into(), json!(record.turn_id));
                origin.extend(pre_annotations);
                crate::reconcile::settle_result(
                    deps,
                    &cfg,
                    &mut data,
                    &mut origin,
                    checkpoint.reconciled.as_deref(),
                    &namespace,
                    &function_id,
                    &arguments,
                    crate::reconcile::contract_in_context(&record, &namespace, &function_id),
                )
                .await;
                let entry_id =
                    ids::function_result_entry_id(&record.turn_id, &req.function_call_id);
                let data = crate::side_chat::consult::mask::result(&record, data);
                let message = AgentMessage::FunctionResult(FunctionResultMessage {
                    role: FunctionResultRoleTag::FunctionResult,
                    function_call_id: req.function_call_id.clone(),
                    function_id,
                    content: data.content,
                    details: data.details,
                    is_error: data.is_error,
                    timestamp: AgentMessage::now_ms(),
                });
                session
                    .append(
                        &record.session_id,
                        &message,
                        Some(&entry_id),
                        None,
                        Some(&Value::Object(origin)),
                    )
                    .await?;
                apply_deferred_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &req.function_call_id,
                    Vec::new(),
                );
                if let Some(cp) = record.calls.get_mut(&req.function_call_id) {
                    cp.state = CallState::Done;
                    cp.entry_id = Some(entry_id);
                    cp.held_by = None;
                    cp.child_session_id = child.as_ref().map(|c| c.session_id.clone());
                    cp.child_turn_id = child.as_ref().map(|c| c.turn_id.clone());
                    cp.child_session_reused = child.as_ref().is_some_and(|c| c.reused);
                }
                let turn_resumed = persist_and_maybe_resume(deps, &cfg, &mut record).await?;
                return Ok(FunctionResolveResponse {
                    resolved: true,
                    turn_resumed,
                });
            }
            // The release path runs OUTSIDE the turn loop, so re-apply the
            // filesystem scope stamp the loop would have added: without it an
            // approved shell/coder call runs un-scoped (the session's picked
            // directory becomes unreachable) and a model-supplied fs_scope
            // recovered from the transcript would survive un-stripped.
            let session_grants = crate::filesystem_grants::roots(
                &deps.iii,
                &record.session_id,
                cfg.session_timeout_ms,
            )
            .await?;
            let trusted_roots = union_roots(
                crate::filesystem_scope::session_grants_in(&namespace, &implicit, &session_grants)
                    .to_vec(),
                req.fs_scope
                    .as_ref()
                    .map(|s| s.grants.clone())
                    .unwrap_or_default(),
            );
            let filesystem_root = record.options.filesystem_root().map(str::to_string);
            let arguments = crate::filesystem_scope::inject(
                &function_id,
                arguments,
                filesystem_root.as_deref(),
                &trusted_roots,
                crate::filesystem_scope::release_boundary(
                    checkpoint.held_arguments.as_ref(),
                    deps.filesystem_boundary(&function_id, Some(&record.options))
                        .await,
                ),
            );
            if let Some(cp) = record.calls.get_mut(&req.function_call_id) {
                cp.state = CallState::Dispatched;
            }
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
            crate::session_status::write_phase(deps, &record, "running tools").await;

            let policy = crate::policy::CompiledPolicy::from(record.options.functions.as_ref());
            // Held, but still the agent's own call.
            let engine = deps.engine().await.for_agent_call();
            // Held calls resume outside the inline loop, so use the same
            // invocation chokepoint to keep subscription session injection/owner
            // checks.
            let call = crate::policy::PlannedCall {
                id: req.function_call_id.clone(),
                function_id: function_id.clone(),
                arguments: arguments.clone(),
                kind: crate::policy::CallKind::Call,
                namespace: checkpoint.namespace.clone(),
            };
            let Some(raw) = crate::turn_loop::invoke_unless_stopped(
                deps, &engine, &policy, &record, &call, &arguments,
            )
            .await
            else {
                // The stop waits for this session's lock to end the turn. If it
                // cannot, the step this resumes sees the same signal.
                crate::turn_loop::append_stopped(&session, &mut record, &call).await?;
                let turn_resumed = persist_and_maybe_resume(deps, &cfg, &mut record).await?;
                return Ok(FunctionResolveResponse {
                    resolved: true,
                    turn_resumed,
                });
            };
            let info_raw = (function_id == "engine::functions::info").then(|| raw.clone());
            let post_outcome = deps
                .hooks
                .run_post_call(
                    &record,
                    record.step,
                    &req.function_call_id,
                    &function_id,
                    &namespace,
                    &arguments,
                    raw,
                )
                .await;
            let (data, annotations, moved_root) = match post_outcome {
                crate::hooks::runner::PostCallOutcome::Result {
                    result,
                    annotations,
                    fs_scope_root,
                } => (result, annotations, fs_scope_root),
                crate::hooks::runner::PostCallOutcome::Hold {
                    held_by,
                    annotations: _,
                } => {
                    if let Some(cp) = record.calls.get_mut(&req.function_call_id) {
                        cp.state = CallState::Pending;
                        cp.held_by = Some(held_by);
                        cp.held_arguments = Some(arguments.clone());
                        cp.pending_at = Some(AgentMessage::now_ms());
                    }
                    record.status = TurnStatus::AwaitingFunctions;
                    record.updated_at = AgentMessage::now_ms();
                    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                    crate::session_status::write_phase(
                        deps,
                        &record,
                        crate::session_status::PARKED_PHASE,
                    )
                    .await;
                    return Ok(FunctionResolveResponse {
                        resolved: true,
                        turn_resumed: false,
                    });
                }
            };
            let (mut data, contract_updates) = match info_raw {
                Some(raw) => crate::call::prepare_info_result(
                    &req.function_call_id,
                    &arguments,
                    &data,
                    &record.function_contract_ledger,
                    raw == data,
                ),
                None => (data, Vec::new()),
            };

            let entry_id = ids::function_result_entry_id(&record.turn_id, &req.function_call_id);
            let mut origin = serde_json::Map::new();
            origin.insert("turn_id".into(), json!(record.turn_id));
            for (k, v) in pre_annotations {
                origin.insert(k, v);
            }
            for (k, v) in annotations {
                origin.insert(k, v);
            }
            // Repairs applied before the hold (MOT-4847) ride on the
            // checkpoint: settle exactly as the turn loop would have. The
            // diagnosis reads the arguments without the harness's own stamp.
            let mut unstamped = arguments.clone();
            if let Some(map) = unstamped.as_object_mut() {
                map.remove(crate::filesystem_scope::FS_SCOPE_FIELD);
            }
            crate::reconcile::settle_result(
                deps,
                &cfg,
                &mut data,
                &mut origin,
                checkpoint.reconciled.as_deref(),
                &namespace,
                &function_id,
                &unstamped,
                crate::reconcile::contract_in_context(&record, &namespace, &function_id),
            )
            .await;
            let moved_from = crate::turn_loop::adopt_moved_root(&mut record, &mut data, moved_root);
            // A released file call feeds the read ledger (chat-ux W2.2).
            let file_result = (namespace == implicit
                && crate::context_items::files::file_function(&function_id).is_some())
            .then(|| (function_id.clone(), data.clone()));
            let data = crate::side_chat::consult::mask::result(&record, data);
            let message = AgentMessage::FunctionResult(FunctionResultMessage {
                role: FunctionResultRoleTag::FunctionResult,
                function_call_id: req.function_call_id.clone(),
                function_id,
                content: data.content,
                details: data.details,
                is_error: data.is_error,
                timestamp: AgentMessage::now_ms(),
            });
            session
                .append(
                    &record.session_id,
                    &message,
                    Some(&entry_id),
                    None,
                    Some(&Value::Object(origin)),
                )
                .await?;
            apply_deferred_contract_updates_after_append(
                &mut record.function_contract_ledger,
                &req.function_call_id,
                contract_updates,
            );
            if let Some((function_id, data)) = file_result {
                crate::file_ledger::record_result(
                    deps,
                    &record.session_id,
                    &function_id,
                    &arguments,
                    &data,
                    &entry_id,
                    record.options.filesystem_root(),
                )
                .await;
            }
            if let Some(cp) = record.calls.get_mut(&req.function_call_id) {
                cp.state = CallState::Done;
                cp.entry_id = Some(entry_id);
            }
            // Mirror before the `?`: the result is already in the transcript,
            // and a retried resolve skips a call that is no longer pending.
            let resumed = persist_and_maybe_resume(deps, &cfg, &mut record).await;
            if let Some(from) = moved_from {
                crate::turn_loop::mirror_moved_root(&session, &record, &from).await;
            }
            let turn_resumed = resumed?;
            Ok(FunctionResolveResponse {
                resolved: true,
                turn_resumed,
            })
        }
        other => Err(HarnessError::InvalidRequest(format!(
            "unknown resolve action `{other}`"
        ))),
    }
}

/// Persist the record; if no calls remain pending, resume the turn (bump step,
/// re-enqueue) and report `true`.
async fn persist_and_maybe_resume(
    deps: &Deps,
    cfg: &crate::config::WorkerConfig,
    record: &mut crate::types::turn::TurnRecord,
) -> Result<bool, HarnessError> {
    let still_pending = record.calls.values().any(|c| c.state == CallState::Pending);
    if still_pending {
        record.updated_at = AgentMessage::now_ms();
        crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await?;
        crate::session_status::write_phase(deps, record, crate::session_status::PARKED_PHASE).await;
        return Ok(false);
    }
    crate::turn_loop::advance(deps, record).await?;
    Ok(true)
}

/// Recover a held call's (unwrapped) arguments from the transcript — the
/// model's ORIGINAL arguments, without any hook-chain mutations. Fallback for
/// checkpoints written before `held_arguments` was persisted; scans assistant
/// messages for the function_call block with this id.
async fn find_call_arguments(
    deps: &Deps,
    record: &crate::types::turn::TurnRecord,
    call_id: &str,
) -> Option<Value> {
    let session = deps.session().await;
    let entries = session.messages(&record.session_id, false).await.ok()?;
    let expose = record
        .options
        .functions
        .as_ref()
        .map(|f| f.expose)
        .unwrap_or(crate::types::turn::ExposeMode::AgentCall);
    for entry in entries.into_iter().rev() {
        if let Some(AgentMessage::Assistant(a)) = entry.message {
            for planned in crate::policy::plan_calls(&a, expose) {
                if planned.id == call_id {
                    return Some(planned.arguments);
                }
            }
        }
    }
    None
}

/// Recover a held call's `agent_call` wrapper description from the
/// transcript, for the hooks after the holder.
async fn find_call_description(
    deps: &Deps,
    record: &crate::types::turn::TurnRecord,
    call_id: &str,
) -> Option<String> {
    let session = deps.session().await;
    let entries = session.messages(&record.session_id, false).await.ok()?;
    entries
        .into_iter()
        .rev()
        .find_map(|entry| match entry.message {
            Some(AgentMessage::Assistant(a)) => {
                crate::turn_loop::call_description(&a.content, call_id).map(str::to_string)
            }
            _ => None,
        })
}

/// Resolve a parked parent call from a finishing child (harness.md §
/// Sub-agents). `completed` delivers the child's result; `failed`/`cancelled`
/// deliver an `is_error`.
///
/// Returns whether the parent turn actually consumed the resolution. A
/// fire-and-forget spawn settles its call `Done` at spawn time and the parent
/// turn has usually completed by the time the child finishes, so both
/// `resolve` gates return `not_resolved` — the child's end reaches the parent
/// through its child report (`child_report`).
pub async fn resolve_parent(
    deps: &Deps,
    parent: &crate::types::turn::ParentLink,
    status: &str,
    result: Option<&Value>,
    reason: Option<&str>,
) -> bool {
    // Lock-free pre-check. Every caller is a child-finalize tail that still
    // holds the CHILD session lock; `resolve` below takes the PARENT lock. A
    // parent turn holding its own lock while spawning into this child (the
    // in-turn re-task) waits on the child lock — taking the parent lock here
    // unconditionally is an AB-BA deadlock. Fire-and-forget children have no
    // parked parent call, so skip the lock when there is nothing to resolve;
    // a genuinely parked parent is between steps and its lock is free.
    // `resolve` re-validates under the lock, so this stale read only skips.
    let cfg = deps.cfg().await;
    // On a state read error, fall through and let `resolve` report it.
    if let Ok(record) =
        crate::state::get_turn(&deps.iii, &parent.session_id, cfg.session_timeout_ms).await
    {
        let pending = record.is_some_and(|r| {
            r.turn_id == parent.turn_id
                && !r.status.is_terminal()
                && r.calls
                    .get(&parent.function_call_id)
                    .is_some_and(|c| c.state == CallState::Pending)
        });
        if !pending {
            return false;
        }
    }
    let (content, details, is_error) = if status == "completed" {
        let text = result.map(render_text).unwrap_or_default();
        (
            vec![ContentBlock::text(text)],
            result.cloned().unwrap_or(Value::Null),
            false,
        )
    } else {
        let msg = reason.unwrap_or(status).to_string();
        let mut details = json!({ "error": status, "message": msg });
        if let Some(partial) = result {
            details["partial_result"] = partial.clone();
        }
        (vec![ContentBlock::text(msg.clone())], details, true)
    };
    let req = FunctionResolveRequest {
        session_id: parent.session_id.clone(),
        turn_id: parent.turn_id.clone(),
        function_call_id: parent.function_call_id.clone(),
        action: Some("deliver".to_string()),
        fs_scope: None,
        content: Some(content),
        is_error: Some(is_error),
        details: Some(details),
        by_card: false,
        checked_holder: None,
    };
    // Boxed: every child finalize awaits this inline, and a debug build reserves
    // `resolve`'s large state in each of their frames (`turn_loop::stack_tests`).
    match Box::pin(resolve(deps, req)).await {
        Ok(resp) => resp.resolved,
        Err(e) => {
            tracing::warn!(
                parent_session = %parent.session_id,
                error = %e,
                "resolving parent call from child completion failed"
            );
            false
        }
    }
}

/// Whether a pending checkpoint should be resolved by the expiry sweep.
/// Approval/hook holds (`held_by`) never expire; sub-agent child pendings do.
fn pending_call_expired(
    cp: &crate::types::turn::CallCheckpoint,
    default_timeout_ms: u64,
    now: i64,
) -> bool {
    if cp.state != CallState::Pending {
        return false;
    }
    if cp.held_by.is_some() {
        return false;
    }
    let timeout = cp.pending_timeout_ms.unwrap_or(default_timeout_ms);
    let pending_at = cp.pending_at.unwrap_or(now);
    now.saturating_sub(pending_at) as u64 >= timeout
}

/// Resolve every pending call past its `pending_timeout_ms` with an error,
/// from `records` (the sweep's full read, [`crate::inflight::read_all_turns`]).
pub async fn sweep_expired(
    deps: &Deps,
    records: &[crate::types::turn::TurnRecord],
) -> Result<u64, HarnessError> {
    let cfg = deps.cfg().await;
    let now = AgentMessage::now_ms();
    day_count::heal(deps, records).await;

    // Collect expired (session, turn, call) tuples first; resolve re-reads.
    let mut expired: Vec<(String, String, String)> = Vec::new();
    for record in records {
        if record.status != TurnStatus::AwaitingFunctions {
            continue;
        }
        for (call_id, cp) in &record.calls {
            if pending_call_expired(cp, cfg.default_pending_timeout_ms, now) {
                expired.push((
                    record.session_id.clone(),
                    record.turn_id.clone(),
                    call_id.clone(),
                ));
            }
        }
    }

    let mut resolved = 0;
    for (session_id, turn_id, call_id) in expired {
        let req = FunctionResolveRequest {
            session_id,
            turn_id,
            function_call_id: call_id,
            action: Some("deliver".to_string()),
            fs_scope: None,
            content: Some(vec![ContentBlock::text(
                "pending call timed out".to_string(),
            )]),
            is_error: Some(true),
            details: Some(json!({ "error": "pending_timeout" })),
            by_card: false,
            checked_holder: None,
        };
        match resolve(deps, req).await {
            Ok(r) if r.resolved => resolved += 1,
            _ => {}
        }
    }
    Ok(resolved)
}

pub(crate) fn not_resolved() -> FunctionResolveResponse {
    FunctionResolveResponse {
        resolved: false,
        turn_resumed: false,
    }
}

/// A tombstoned session never resumes, but deletion treats an unresolved
/// external pending call as unconfirmed: dropping its late result would leave
/// a subtree that can neither run nor be deleted. Consume the result WITHOUT
/// a transcript entry or a step, and once no unconfirmed external call is
/// left, finalize the parked turn as cancelled and signal the deletion waiter.
/// Every other tombstoned resolve stays a no-op. Caller holds the session lock.
async fn settle_tombstoned(
    deps: &Deps,
    req: &FunctionResolveRequest,
) -> Result<FunctionResolveResponse, HarnessError> {
    if req
        .action
        .as_deref()
        .is_some_and(|action| action != "deliver")
    {
        return Ok(not_resolved());
    }
    let cfg = deps.cfg().await;
    let Some(mut record) =
        crate::state::get_turn(&deps.iii, &req.session_id, cfg.session_timeout_ms).await?
    else {
        return Ok(not_resolved());
    };
    if record.turn_id != req.turn_id || record.status.is_terminal() {
        return Ok(not_resolved());
    }
    let Some(checkpoint) = record.calls.get_mut(&req.function_call_id) else {
        return Ok(not_resolved());
    };
    if checkpoint.state != CallState::Pending
        || checkpoint.held_by.is_some()
        || checkpoint.child_session_id.is_some()
    {
        return Ok(not_resolved());
    }
    checkpoint.state = CallState::Done;
    if crate::functions::stop::has_unconfirmed_external_pending(&record) {
        record.updated_at = AgentMessage::now_ms();
        crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
    } else {
        // Boxed: finalizing may resolve a legacy parked parent, re-entering
        // `resolve` through `resolve_parent`.
        Box::pin(crate::turn_loop::finalize_cancelled(
            deps,
            &deps.session().await,
            &mut record,
            "cancelled by deletion",
        ))
        .await?;
    }
    deps.deletion_changed.notify_waiters();
    Ok(FunctionResolveResponse {
        resolved: true,
        turn_resumed: false,
    })
}

fn render_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn union_roots(session_roots: Vec<String>, fs_scope_grants: Vec<String>) -> Vec<String> {
    session_roots
        .into_iter()
        .chain(fs_scope_grants)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::turn::{CallCheckpoint, CallState, FunctionContractLedgerEntry};

    #[test]
    fn deferred_sibling_info_results_wait_for_context_validation_before_reuse() {
        let details = json!({
            "function_id": "worker::function",
            "request_schema": { "type": "object" },
            "response_schema": { "type": "object" }
        });
        let data = crate::call::ResultData {
            content: vec![ContentBlock::text(details.to_string())],
            is_error: false,
            details,
        };
        let arguments = json!({ "function_id": "worker::function" });
        let mut ledger = BTreeMap::new();

        let (first, updates) =
            crate::call::prepare_info_result("held-1", &arguments, &data, &ledger, true);
        apply_deferred_contract_updates_after_append(&mut ledger, "held-1", updates);

        let (second, updates) =
            crate::call::prepare_info_result("held-2", &arguments, &data, &ledger, true);
        assert_eq!(second.content, first.content, "a sibling result stays full");
        apply_deferred_contract_updates_after_append(&mut ledger, "held-2", updates);

        crate::call::retain_visible_contract_sources(
            &mut ledger,
            &[json!({
                "role": "function_result",
                "function_call_id": "held-2",
                "function_id": "engine::functions::info",
                "content": serde_json::to_value(&second.content).unwrap()
            })],
        );
        let (third, updates) =
            crate::call::prepare_info_result("held-3", &arguments, &data, &ledger, true);

        assert_eq!(
            third.content,
            vec![ContentBlock::text(
                json!({
                    "function_id": "worker::function",
                    "contract_status": "unchanged_in_context",
                    "source_function_call_id": "held-2"
                })
                .to_string()
            )]
        );
        // The marker only counts the repeat; its source stays.
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].1.source_function_call_id, "held-2");
        assert_eq!(updates[0].1.repeats, 1);
        assert_eq!(
            first.content,
            crate::call::prepare_info_result("probe", &arguments, &data, &Default::default(), true)
                .0
                .content,
            "the first result is the full (response-schema-stripped) rendering"
        );
    }

    #[test]
    fn deferred_result_append_invalidates_every_contract_using_its_reused_call_id() {
        let reused_source = FunctionContractLedgerEntry {
            contract_digest: "contract".into(),
            source_function_call_id: "held-call".into(),
            source_content_digest: "content".into(),
            eligible: true,
            repeats: 0,
        };
        let unrelated_source = FunctionContractLedgerEntry {
            contract_digest: "other".into(),
            source_function_call_id: "other-call".into(),
            source_content_digest: "other-content".into(),
            eligible: true,
            repeats: 0,
        };
        let mut ledger = std::collections::BTreeMap::from([
            ("worker::one".into(), reused_source.clone()),
            ("worker::two".into(), reused_source),
            ("worker::other".into(), unrelated_source.clone()),
        ]);

        apply_deferred_contract_updates_after_append(&mut ledger, "held-call", Vec::new());

        assert_eq!(
            ledger,
            std::collections::BTreeMap::from([("worker::other".into(), unrelated_source)])
        );
    }

    fn cp(
        state: CallState,
        held_by: Option<&str>,
        timeout_ms: Option<u64>,
        pending_at: i64,
    ) -> CallCheckpoint {
        CallCheckpoint {
            state,
            function_id: Some("shell::run".into()),
            entry_id: None,
            child_session_id: if held_by.is_none() && timeout_ms.is_some() {
                Some("child".into())
            } else {
                None
            },
            child_turn_id: if held_by.is_none() && timeout_ms.is_some() {
                Some("t_child".into())
            } else {
                None
            },
            child_session_reused: false,
            held_by: held_by.map(str::to_string),
            held_arguments: None,
            reconciled: None,
            pending_timeout_ms: timeout_ms,
            pending_at: Some(pending_at),
            namespace: None,
        }
    }

    #[test]
    fn approval_hold_never_expires() {
        let now = 1_000_000;
        let checkpoint = cp(
            CallState::Pending,
            Some("approval::gate"),
            None,
            now - 999_999,
        );
        assert!(!pending_call_expired(&checkpoint, 1_800_000, now));
    }

    #[test]
    fn sub_agent_pending_expires_past_wait_guard() {
        let now = 1_000_000;
        let fresh = cp(CallState::Pending, None, Some(60_000), now - 30_000);
        assert!(!pending_call_expired(&fresh, 1_800_000, now));
        let stale = cp(CallState::Pending, None, Some(60_000), now - 60_000);
        assert!(pending_call_expired(&stale, 1_800_000, now));
    }

    #[test]
    fn sub_agent_pending_uses_default_timeout_when_unset() {
        let now = 1_000_000;
        let default = 1_800_000;
        let stale = cp(CallState::Pending, None, None, now - default as i64);
        assert!(pending_call_expired(&stale, default, now));
    }

    #[test]
    fn union_roots_dedupes_session_and_one_shot_roots() {
        assert_eq!(
            union_roots(
                vec!["/session".to_string(), "/shared".to_string()],
                vec!["/once".to_string(), "/shared".to_string()],
            ),
            vec![
                "/once".to_string(),
                "/session".to_string(),
                "/shared".to_string()
            ]
        );
    }
}
