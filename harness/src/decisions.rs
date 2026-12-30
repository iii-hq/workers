//! Answers to held calls: taken at once, carried out after.
//!
//! `harness::function::resolve` releases a held call by running it, under the
//! session's lock. Answering only when that ended made whoever approved a
//! long function wait for it and read a timeout, and an answer to a second
//! call of the same step wait behind the first.
//!
//! [`accept`] records the answer ([`SCOPE`], one compare-and-set the state
//! worker saves before it replies) and returns; a task then carries it out
//! ([`crate::deferred::resolve_recorded`]). From the reply on the answer is
//! the harness's: the record leaves only after the call settled, so an answer
//! a harness took before it died is carried out by the next one ([`recover`]).
//! A call that was already running then is closed as interrupted, never run a
//! second time.
//!
//! The first answer to a hold stands, and is what every later one is told
//! ([`standing`]): from the record here until it leaves, then from the call
//! ([`crate::types::turn::CallCheckpoint::answers`]), for as long as its turn
//! is the session's last. `pending_at` tells the holds of one call apart: a
//! call held again (a folder it may not reach) takes a new answer while the
//! record of the last one still leaves.

use std::time::{Duration, Instant};

use iii_helpers::observability::opentelemetry::{Context, trace::FutureExt as _};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ask_store::{RelayCaller, is_registrant};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::function_resolve::{FunctionResolveRequest, FunctionResolveResponse};
use crate::types::turn::{CallCheckpoint, CallState, HoldAnswer, TurnRecord};

/// `harness_decision/<session_id>/<function_call_id>`. Private: a public state
/// write here would approve a call.
pub(crate) const SCOPE: &str = "harness_decision";

/// A hook tells the person of a hold just before the step stores it: how long
/// an answer that came in between waits to see it.
const HOLD_STORED_WITHIN: Duration = Duration::from_secs(5);
const HOLD_POLL: Duration = Duration::from_millis(25);

/// Tries at carrying one answer out before it is left to [`recover`], waiting
/// this long after the first, then twice as long each time.
const ATTEMPTS: u32 = 5;
const RETRY_AFTER: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Decision {
    request: FunctionResolveRequest,
    /// The answered hold's own `pending_at`.
    #[serde(default)]
    pending_at: Option<i64>,
}

impl Decision {
    fn key(&self) -> String {
        format!(
            "{}/{}",
            self.request.session_id, self.request.function_call_id
        )
    }

    fn releases(&self) -> bool {
        self.request.action.as_deref() == Some("execute")
    }

    fn answers_the_hold_of(&self, other: &Self) -> bool {
        self.request.turn_id == other.request.turn_id && self.pending_at == other.pending_at
    }
}

/// Take an answer to a held call. A call no hook held (an external result, a
/// sub-agent of an older turn) settles before this returns, as nobody waits on
/// a function there.
pub async fn accept(
    deps: &Deps,
    mut request: FunctionResolveRequest,
) -> Result<FunctionResolveResponse, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    match request.action.as_deref() {
        None | Some("deliver" | "execute") => {}
        Some("read") => return Ok(refused(deps, &request, timeout).await),
        _ => return settle_now(deps, request).await,
    }
    let asked = Instant::now();
    let (turn_resumed, pending_at) = loop {
        let turn = crate::state::get_turn_unhydrated(&deps.iii, &request.session_id, timeout)
            .await?
            .filter(|turn| turn.turn_id == request.turn_id && !turn.status.is_terminal());
        let Some(turn) = turn else {
            return Ok(refused(deps, &request, timeout).await);
        };
        match turn.calls.get(&request.function_call_id) {
            Some(call) if call.state == CallState::Pending && call.held_by.is_some() => {
                only_its_holder(deps, &request.function_call_id, call).await?;
                request.checked_holder = call.held_by.clone();
                let last = !waits_on_another(&turn, &request.function_call_id);
                break (last, call.pending_at);
            }
            Some(call) if call.state == CallState::Pending => {
                return settle_now(deps, request).await;
            }
            Some(call) if call.state == CallState::Done => {
                return Ok(refused(deps, &request, timeout).await);
            }
            // A step runs, and may be about to store the hold.
            _ if deps.locks.in_use(&request.session_id) && asked.elapsed() < HOLD_STORED_WITHIN => {
                tokio::time::sleep(HOLD_POLL).await;
            }
            _ => return Ok(refused(deps, &request, timeout).await),
        }
    };
    if crate::functions::delete_session_tree::guard_owner(deps, &request.session_id)
        .await?
        .is_some()
    {
        return Ok(refused(deps, &request, timeout).await);
    }
    let decision = Decision {
        request,
        pending_at,
    };
    if !record(deps, &decision, timeout).await? {
        return Ok(refused(deps, &decision.request, timeout).await);
    }
    start(deps, decision);
    Ok(FunctionResolveResponse {
        resolved: true,
        turn_resumed,
        answer: None,
    })
}

/// A held call waits for the worker whose hook holds it: any other caller is
/// refused, and the call keeps waiting.
async fn only_its_holder(
    deps: &Deps,
    call_id: &str,
    call: &CallCheckpoint,
) -> Result<(), HarnessError> {
    let Some(holder) = &call.held_by else {
        return Ok(());
    };
    if Box::pin(is_registrant(deps, &RelayCaller::current(), holder)).await? {
        return Ok(());
    }
    Err(HarnessError::rejected(
        "function.resolve_not_holder",
        format!("{holder} holds this call: only the worker that registers it may settle it."),
        json!({ "function_call_id": call_id, "held_by": holder }),
    ))
}

/// Boxed: it holds the whole pipeline of a released call, which would grow
/// every [`accept`] on the stack.
async fn settle_now(
    deps: &Deps,
    request: FunctionResolveRequest,
) -> Result<FunctionResolveResponse, HarnessError> {
    Box::pin(crate::deferred::resolve(deps, request)).await
}

/// `request` decides nothing: say the answer that stands instead.
async fn refused(
    deps: &Deps,
    request: &FunctionResolveRequest,
    timeout: u64,
) -> FunctionResolveResponse {
    let answer = standing(deps, request, timeout).await;
    FunctionResolveResponse {
        answer: answer.unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read the answer that stands for a hold");
            None
        }),
        ..Default::default()
    }
}

/// The answer the hold `request` names got, if it is known.
async fn standing(
    deps: &Deps,
    request: &FunctionResolveRequest,
    timeout: u64,
) -> Result<Option<HoldAnswer>, HarnessError> {
    let Some(hold) = request.hold else {
        return Ok(None);
    };
    let (session, call) = (&request.session_id, &request.function_call_id);
    // The record first: it leaves only once the call has the answer.
    let key = format!("{session}/{call}");
    let on_record = crate::state::state_get(&deps.iii, SCOPE, &key, timeout).await?;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session, timeout).await?;
    let given = turn.and_then(|turn| {
        let answers = &turn.calls.get(call)?.answers;
        let given = answers.iter().find(|given| given.hold == Some(hold))?;
        Some(given.answer)
    });
    Ok(given.or_else(|| {
        let decision: Decision = serde_json::from_value(on_record).ok()?;
        (decision.request.hold == Some(hold)).then(|| match decision.releases() {
            true => HoldAnswer::Released,
            false => HoldAnswer::Delivered,
        })
    }))
}

fn waits_on_another(turn: &TurnRecord, call_id: &str) -> bool {
    turn.calls
        .iter()
        .any(|(id, call)| id != call_id && call.state == CallState::Pending)
}

/// Record `decision` as its hold's answer. `false` when the hold has another
/// one. The same answer again (its first reply never arrived) stands as given.
async fn record(deps: &Deps, decision: &Decision, timeout: u64) -> Result<bool, HarnessError> {
    let key = decision.key();
    let mut expected = None;
    for _ in 0..8 {
        let found = crate::state::cas_value_saved(
            &deps.iii,
            SCOPE,
            &key,
            expected,
            to_value(decision)?,
            timeout,
        )
        .await?;
        let Some(found) = found else {
            return Ok(true);
        };
        match serde_json::from_value::<Decision>(found.clone()) {
            Ok(standing) if standing.answers_the_hold_of(decision) => {
                return Ok(standing.releases() == decision.releases());
            }
            // An earlier hold's, on its way out, or already gone.
            _ => expected = (!found.is_null()).then_some(found),
        }
    }
    Err(HarnessError::State(format!("concurrent answers to {key}")))
}

fn to_value(decision: &Decision) -> Result<Value, HarnessError> {
    serde_json::to_value(decision)
        .map_err(|e| HarnessError::State(format!("decision serialize: {e}")))
}

/// Carry `decision` out on its own task, unless one of this process already is.
fn start(deps: &Deps, decision: Decision) {
    let hold = format!("{}@{:?}", decision.key(), decision.pending_at);
    let Some(running) = deps.deciding.enter_alone(&hold) else {
        return;
    };
    let deps = deps.clone();
    let task = async move {
        let _running = running;
        let mut wait = RETRY_AFTER;
        for attempt in 1..=ATTEMPTS {
            let Err(error) = carry_out(&deps, &decision).await else {
                return;
            };
            tracing::warn!(hold, attempt, %error, "could not carry out the answer to a held call");
            if attempt < ATTEMPTS {
                tokio::time::sleep(wait).await;
                wait *= 2;
            }
        }
    };
    tokio::spawn(task.with_context(Context::current()));
}

async fn carry_out(deps: &Deps, decision: &Decision) -> Result<(), HarnessError> {
    Box::pin(crate::deferred::resolve_recorded(
        deps,
        decision.request.clone(),
        decision.pending_at,
    ))
    .await?;
    let timeout = deps.cfg().await.session_timeout_ms;
    // Only this answer: a later hold's may be here by now.
    crate::state::cas_value(
        &deps.iii,
        SCOPE,
        &decision.key(),
        Some(to_value(decision)?),
        Value::Null,
        timeout,
    )
    .await
    .map(|_| ())
}

/// Carry out every answer on record that no task here is carrying out: a
/// harness that died took it, or the state worker was away for all of its
/// [`ATTEMPTS`]. Run with the orphaned-turn passes ([`crate::inflight::run`]).
pub async fn recover(deps: &Deps) {
    let timeout = deps.cfg().await.session_timeout_ms;
    match crate::state::state_list(&deps.iii, SCOPE, timeout).await {
        Ok(listed) => {
            for decision in crate::state::parse_list::<Decision>(&listed) {
                start(deps, decision);
            }
        }
        Err(error) => tracing::warn!(%error, "could not read the answers to held calls"),
    }
}
