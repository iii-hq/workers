//! Durable hard-budget ledgers. A root harness session and its in-turn
//! sub-agents share a per-session ledger (`harness_budget`, keyed by the root
//! session id). The sessions of one workflow run also share a run ledger
//! (`harness_budget_ledger`, keyed by an opaque id) that only the workflow
//! worker may join; a turn on both charges both.
//!
//! Each generation reserves its worst-case input/output usage before calling
//! the router, then reconciles the reservation with the provider's actual
//! usage. The existing per-key in-process lock serializes sibling sessions
//! against the same ledger; the state worker makes the counters durable.
//! Each reservation is listed by id until settled, so a second settle
//! charges nothing; on an objective ledger (`wfo:`) the ones nothing can
//! settle any more (a dead process's, a failed settle's) are charged in full.

use std::collections::{BTreeMap, HashSet};
use std::sync::{LazyLock, Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::budget::{BudgetReport, CostAmounts, StrandedAmounts, TokenAmounts};
use crate::types::event::Usage;
use crate::types::model::Pricing;
use crate::types::turn::{BudgetLedger, TurnOptions, TurnRecord};

const BUDGET_SCOPE: &str = "harness_budget";
/// Run ledgers named so live across runs (objectives): only they charge
/// reservations stranded by a restart.
const OBJECTIVE_PREFIX: &str = "wfo:";
/// Apart from `harness_budget`: a session whose id equals a ledger id must
/// never join that ledger.
const LEDGER_SCOPE: &str = "harness_budget_ledger";
// shortcut: the trusted worker name is fixed; a compose key other than
// "workflow" refuses every join, make it a config list if operators rename the worker
const LEDGER_WORKER: &str = "workflow";
const MAX_LEDGER_ID_CHARS: usize = 128;
const MICRO_USD_PER_USD: f64 = 1_000_000.0;
/// How often a generation waiting on a run ledger re-reads it.
const RESERVE_POLL: std::time::Duration = std::time::Duration::from_millis(250);
/// The ids of this process's [`BudgetReservation`]s still alive: only their
/// turns can settle them.
static LIVE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct BudgetState {
    /// The root session id, or the id of a run ledger (the name is kept so
    /// stored rows parse).
    root_session_id: String,
    max_total_tokens: Option<u64>,
    used_tokens: u64,
    reserved_tokens: u64,
    max_cost_microusd: Option<u64>,
    used_cost_microusd: u64,
    reserved_cost_microusd: u64,
    /// The reservations not settled yet, by id. `reserved_*` stay the
    /// authoritative counters.
    #[serde(default)]
    open: BTreeMap<String, OpenReservation>,
    /// Charged in full from reservations an earlier harness process left
    /// open; already part of `used_*`.
    #[serde(default)]
    stranded_tokens: u64,
    #[serde(default)]
    stranded_cost_microusd: u64,
    /// How many times `harness::budget::raise` changed the limits.
    #[serde(default)]
    limits_rev: u32,
    /// Objective ledgers only: at most this many entries in `open`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_parallel: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct OpenReservation {
    tokens: u64,
    cost_microusd: u64,
    /// The harness process that made it ([`boot_id`]).
    boot: String,
}

/// One ledger a turn charges: where it is stored and the limits it was
/// frozen with.
#[derive(PartialEq)]
struct Target<'a> {
    scope: &'static str,
    key: &'a str,
    max_total_tokens: Option<u64>,
    max_cost_microusd: Option<u64>,
    max_parallel: Option<u32>,
}

impl BudgetState {
    fn new(target: &Target<'_>) -> Self {
        Self {
            root_session_id: target.key.to_string(),
            max_total_tokens: target.max_total_tokens,
            used_tokens: 0,
            reserved_tokens: 0,
            max_cost_microusd: target.max_cost_microusd,
            used_cost_microusd: 0,
            reserved_cost_microusd: 0,
            open: BTreeMap::new(),
            stranded_tokens: 0,
            stranded_cost_microusd: 0,
            limits_rev: 0,
            max_parallel: target.max_parallel,
        }
    }

    fn verify_limits(&self, target: &Target<'_>) -> Result<(), HarnessError> {
        // Once raised, a session frozen with the older limits keeps working.
        let fits = |frozen: Option<u64>, stored: Option<u64>| {
            frozen == stored
                || self.limits_rev > 0 && matches!((frozen, stored), (Some(f), Some(s)) if f <= s)
        };
        if fits(target.max_total_tokens, self.max_total_tokens)
            && fits(target.max_cost_microusd, self.max_cost_microusd)
            && (self.limits_rev > 0 || target.max_parallel == self.max_parallel)
        {
            return Ok(());
        }
        if target.scope == LEDGER_SCOPE {
            return Err(HarnessError::InvalidRequest(format!(
                "budget ledger {} already exists with other limits; a ledger's limits are frozen when it is created",
                target.key
            )));
        }
        Err(HarnessError::InvalidRequest(
            "execution budgets are frozen when a root session starts and cannot be changed".into(),
        ))
    }

    fn reserve(&mut self, reservation: &BudgetReservation) -> Result<(), BudgetRejection> {
        let (requested_tokens, requested_cost_microusd) = (
            reservation.reserved_tokens,
            reservation.reserved_cost_microusd,
        );
        if let Some(limit) = self.max_total_tokens {
            let committed = self.used_tokens.saturating_add(self.reserved_tokens);
            if committed.saturating_add(requested_tokens) > limit {
                return Err(BudgetRejection::Exceeded(format!(
                    "generation requires up to {requested_tokens} tokens, but only {} remain in the shared {limit}-token budget",
                    limit.saturating_sub(committed)
                )));
            }
        }
        if let Some(limit) = self.max_cost_microusd {
            let committed = self
                .used_cost_microusd
                .saturating_add(self.reserved_cost_microusd);
            if committed.saturating_add(requested_cost_microusd) > limit {
                return Err(BudgetRejection::Exceeded(format!(
                    "generation requires up to {}, but only {} remain in the shared {} budget",
                    display_microusd(requested_cost_microusd),
                    display_microusd(limit.saturating_sub(committed)),
                    display_microusd(limit)
                )));
            }
        }
        self.reserved_tokens = self.reserved_tokens.saturating_add(requested_tokens);
        self.reserved_cost_microusd = self
            .reserved_cost_microusd
            .saturating_add(requested_cost_microusd);
        self.open.insert(
            reservation.id.clone(),
            OpenReservation {
                tokens: requested_tokens,
                cost_microusd: requested_cost_microusd,
                boot: boot_id().to_string(),
            },
        );
        Ok(())
    }

    /// True when the request fits beside what is already used: only other
    /// holders' reservations stand in its way.
    fn fits_once_settled(&self, requested_tokens: u64, requested_cost_microusd: u64) -> bool {
        self.max_total_tokens
            .is_none_or(|limit| self.used_tokens.saturating_add(requested_tokens) <= limit)
            && self.max_cost_microusd.is_none_or(|limit| {
                self.used_cost_microusd
                    .saturating_add(requested_cost_microusd)
                    <= limit
            })
    }

    /// A reservation already settled, or never held here, changes nothing:
    /// false.
    fn reconcile(
        &mut self,
        reservation: &BudgetReservation,
        actual_tokens: u64,
        actual_cost_microusd: u64,
    ) -> bool {
        let open = self.release(reservation);
        if open {
            self.used_tokens = self.used_tokens.saturating_add(actual_tokens);
            self.used_cost_microusd = self.used_cost_microusd.saturating_add(actual_cost_microusd);
        }
        open
    }

    /// False when the reservation is not open here.
    fn release(&mut self, reservation: &BudgetReservation) -> bool {
        let Some(open) = self.open.remove(&reservation.id) else {
            return false;
        };
        self.reserved_tokens = self.reserved_tokens.saturating_sub(open.tokens);
        self.reserved_cost_microusd = self
            .reserved_cost_microusd
            .saturating_sub(open.cost_microusd);
        true
    }

    /// On an objective ledger, charge in full each reservation another
    /// harness process left open, or this one no longer holds (its settle
    /// failed): nothing will settle it now, and the provider may have billed
    /// it. True when anything moved.
    // shortcut: "another process" means a dead one: one harness process per
    // engine, as the in-process lock already assumes; key entries by a live
    // process list if harnesses ever share an engine.
    fn recover_stranded(&mut self, scope: &str) -> bool {
        if scope != LEDGER_SCOPE || !self.root_session_id.starts_with(OBJECTIVE_PREFIX) {
            return false;
        }
        let before = self.open.len();
        let boot = boot_id();
        let live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut tokens, mut cost) = (0u64, 0u64);
        self.open.retain(|id, open| {
            let mine = open.boot == boot && live.contains(id);
            if !mine {
                tokens = tokens.saturating_add(open.tokens);
                cost = cost.saturating_add(open.cost_microusd);
            }
            mine
        });
        self.reserved_tokens = self.reserved_tokens.saturating_sub(tokens);
        self.reserved_cost_microusd = self.reserved_cost_microusd.saturating_sub(cost);
        self.used_tokens = self.used_tokens.saturating_add(tokens);
        self.used_cost_microusd = self.used_cost_microusd.saturating_add(cost);
        self.stranded_tokens = self.stranded_tokens.saturating_add(tokens);
        self.stranded_cost_microusd = self.stranded_cost_microusd.saturating_add(cost);
        self.open.len() != before
    }

    /// Lift capped limits; a lower value or an uncapped dimension is refused
    /// and nothing changes. `max_parallel` is set as given.
    fn raise(
        &mut self,
        max_total_tokens: Option<u64>,
        max_cost_microusd: Option<u64>,
        max_parallel: Option<u32>,
    ) -> Result<(), HarnessError> {
        for (name, stored, value) in [
            ("max_total_tokens", self.max_total_tokens, max_total_tokens),
            ("max_cost_usd", self.max_cost_microusd, max_cost_microusd),
        ] {
            match (stored, value) {
                (None, Some(_)) => {
                    return Err(HarnessError::InvalidRequest(format!(
                        "{name} cannot be raised: the ledger has no {name} cap"
                    )));
                }
                (Some(stored), Some(value)) if value < stored => {
                    return Err(HarnessError::InvalidRequest(format!(
                        "{name} cannot be lowered: a raise must be at least the stored limit"
                    )));
                }
                _ => {}
            }
        }
        self.max_total_tokens = max_total_tokens.or(self.max_total_tokens);
        self.max_cost_microusd = max_cost_microusd.or(self.max_cost_microusd);
        self.max_parallel = max_parallel.or(self.max_parallel);
        self.limits_rev = self.limits_rev.saturating_add(1);
        Ok(())
    }

    fn report(&self) -> BudgetReport {
        let remaining = |total: Option<u64>, used: u64, reserved: u64| {
            total.map(|total| total.saturating_sub(used.saturating_add(reserved)))
        };
        let usd = |microusd: u64| microusd as f64 / MICRO_USD_PER_USD;
        BudgetReport {
            id: self.root_session_id.clone(),
            tokens: TokenAmounts {
                total: self.max_total_tokens,
                used: self.used_tokens,
                reserved: self.reserved_tokens,
                remaining: remaining(
                    self.max_total_tokens,
                    self.used_tokens,
                    self.reserved_tokens,
                ),
            },
            cost_usd: CostAmounts {
                total: self.max_cost_microusd.map(usd),
                used: usd(self.used_cost_microusd),
                reserved: usd(self.reserved_cost_microusd),
                remaining: remaining(
                    self.max_cost_microusd,
                    self.used_cost_microusd,
                    self.reserved_cost_microusd,
                )
                .map(usd),
            },
            stranded: StrandedAmounts {
                tokens: self.stranded_tokens,
                cost_usd: usd(self.stranded_cost_microusd),
            },
            max_parallel: self.max_parallel,
            open: self
                .root_session_id
                .starts_with(OBJECTIVE_PREFIX)
                .then_some(self.open.len()),
        }
    }
}

/// What one generation holds: the same amounts on every ledger it charges.
/// Not `Clone`: its drop tells the ledgers nothing will settle it any more.
#[derive(Debug)]
pub struct BudgetReservation {
    id: String,
    held: Vec<(&'static str, String)>,
    reserved_tokens: u64,
    reserved_cost_microusd: u64,
}

impl Drop for BudgetReservation {
    fn drop(&mut self) {
        LIVE.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BudgetRejection {
    Exceeded(String),
    Unavailable(String),
}

impl BudgetRejection {
    pub fn reason(&self) -> &str {
        match self {
            Self::Exceeded(reason) | Self::Unavailable(reason) => reason,
        }
    }
}

#[derive(Debug)]
pub enum ReserveOutcome {
    Unlimited,
    Reserved(BudgetReservation),
    Rejected(BudgetRejection),
    /// The turn was stopped while its generation waited for a run ledger.
    Cancelled,
}

/// Why one ledger did not grant a reservation.
enum Refusal {
    /// A run ledger whose room other sessions' reservations hold: wait.
    Busy,
    Rejected(BudgetRejection),
}

/// This harness process's id, on every reservation it opens.
fn boot_id() -> &'static str {
    static BOOT: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(|| uuid::Uuid::new_v4().to_string());
    &BOOT
}

/// True for the workflow worker's own call (the engine stamps the caller
/// from its connection), never for an observer activation.
pub(crate) fn caller_may_use_ledgers(ctx: Option<&iii_sdk::InvocationCtx>) -> bool {
    ctx.is_some_and(|ctx| {
        ctx.activation.is_none()
            && ctx
                .caller
                .as_ref()
                .and_then(|caller| caller.worker_name.as_deref())
                == Some(LEDGER_WORKER)
    })
}

/// Refuse `what` unless the current invocation is a `direct` call of the
/// workflow worker's.
pub(crate) fn require_ledger_caller(what: &str, direct: bool) -> Result<(), HarnessError> {
    let ctx = iii_sdk::current_invocation();
    if direct && caller_may_use_ledgers(ctx.as_ref()) {
        return Ok(());
    }
    let caller = ctx
        .and_then(|ctx| ctx.caller)
        .and_then(|caller| caller.worker_name)
        .unwrap_or_else(|| "unknown".into());
    Err(HarnessError::InvalidRequest(format!(
        "{what} is reserved for the workflow worker (caller: {caller})"
    )))
}

/// Validate and freeze a root session's requested budget and run ledger.
/// Existing sessions inherit their first turn's ledgers; they cannot acquire
/// a budget after unmetered work has already happened or replace one
/// mid-session. A session whose finished turn charged no run ledger joins
/// one with its next turn, as delivery allows.
pub async fn prepare_root(
    deps: &Deps,
    session_id: &str,
    options: &mut TurnOptions,
    previous: Option<&TurnRecord>,
    ledger: Option<&BudgetLedger>,
) -> Result<(), HarnessError> {
    validate_options(options)?;
    let ledger_target = ledger.map(run_target).transpose()?;

    if let Some(previous) = previous {
        // In stored units: $0.2500001 and $0.25 are the same cap.
        let stored = previous
            .options
            .budget_ledger
            .as_ref()
            .map(run_target)
            .transpose()?;
        match &ledger_target {
            // That finished turn was never part of the run; refusing the join
            // would let any plain send fail a workflow node.
            Some(target) if stored.is_none() && previous.status.is_terminal() => {
                if ledger.is_some_and(|l| l.max_cost_usd.is_some()) {
                    require_pricing(deps, options).await?;
                }
                open(deps, target).await?;
                options.budget_ledger = ledger.cloned();
            }
            Some(_) if ledger_target != stored => {
                return Err(HarnessError::InvalidRequest(
                    "a session's budget ledger is fixed by the first send that names one: it \
                     cannot be changed, or added while the session's turn runs"
                        .into(),
                ));
            }
            _ => options.budget_ledger = previous.options.budget_ledger.clone(),
        }

        let previous_budgeted = previous.options.budget_root_session_id.is_some();
        let requested_budgeted =
            options.max_total_tokens.is_some() || options.max_cost_usd.is_some();

        if !previous_budgeted {
            if requested_budgeted {
                return Err(HarnessError::InvalidRequest(
                    "cannot add an execution budget to an existing unmetered session; start a new session"
                        .into(),
                ));
            }
            return Ok(());
        }

        if options
            .max_total_tokens
            .is_some_and(|value| Some(value) != previous.options.max_total_tokens)
            || options.max_cost_usd.is_some_and(|value| {
                cost_limit_microusd(value).ok()
                    != previous
                        .options
                        .max_cost_usd
                        .and_then(|prior| cost_limit_microusd(prior).ok())
            })
        {
            return Err(HarnessError::InvalidRequest(
                "execution budgets are frozen when a root session starts and cannot be changed"
                    .into(),
            ));
        }

        options.max_total_tokens = previous.options.max_total_tokens;
        options.max_cost_usd = previous.options.max_cost_usd;
        options.budget_root_session_id = previous.options.budget_root_session_id.clone();
        let target = session_target(options)?.ok_or_else(|| {
            HarnessError::State("budgeted turn is missing its root session id".into())
        })?;
        let _guard = deps.locks.guard(&lock_key(target.scope, target.key)).await;
        let state = load_state(deps, target.scope, target.key)
            .await?
            .ok_or_else(|| missing(target.key))?;
        return state.verify_limits(&target);
    }

    if options.max_cost_usd.is_some() || ledger.is_some_and(|l| l.max_cost_usd.is_some()) {
        require_pricing(deps, options).await?;
    }

    if let Some(target) = &ledger_target {
        open(deps, target).await?;
        options.budget_ledger = ledger.cloned();
    }

    if options.max_total_tokens.is_none() && options.max_cost_usd.is_none() {
        return Ok(());
    }
    options.budget_root_session_id = Some(session_id.to_string());
    match session_target(options)? {
        Some(target) => open(deps, &target).await,
        None => Ok(()),
    }
}

/// A cost budget fails closed at every reservation (`reserve`); refuse the
/// send here instead of accepting it and failing the turn at step 0.
async fn require_pricing(deps: &Deps, options: &TurnOptions) -> Result<(), HarnessError> {
    let model = deps
        .router()
        .await
        .models_get(options.provider.as_deref(), &options.model)
        .await;
    if model.and_then(|model| model.pricing).is_none() {
        return Err(HarnessError::InvalidRequest(pricing_unavailable(
            &options.model,
        )));
    }
    Ok(())
}

/// Create the ledger with the target's limits, or check that the existing
/// one has the same limits.
async fn open(deps: &Deps, target: &Target<'_>) -> Result<(), HarnessError> {
    let _guard = deps.locks.guard(&lock_key(target.scope, target.key)).await;
    match load_state(deps, target.scope, target.key).await? {
        Some(state) => state.verify_limits(target),
        None => save_state(deps, target.scope, &BudgetState::new(target)).await,
    }
}

/// Shared by `prepare_root` (send-time refusal) and `reserve` (per-step
/// fail-closed check).
fn pricing_unavailable(model: &str) -> String {
    format!(
        "cannot enforce max_cost_usd for model {model} because no pricing is configured in \
         the model catalog; configure input/output pricing or remove max_cost_usd"
    )
}

/// Reserve one generation's maximum possible charge on the run ledger, then
/// on the per-session ledger; both must have room. Cost budgets fail closed
/// when the selected model lacks usable catalog pricing. A run ledger whose
/// room only other reservations hold is polled, holding nothing, until they
/// settle or the turn is stopped. The handle must live until it is settled.
pub async fn reserve(
    deps: &Deps,
    record: &TurnRecord,
    input_tokens: u64,
    output_tokens: u64,
) -> Result<ReserveOutcome, HarnessError> {
    // The run ledger first: a wait for it must not hold room on the session's own.
    let mut targets = Vec::new();
    if let Some(ledger) = record.options.budget_ledger.as_ref() {
        targets.push(run_target(ledger)?);
    }
    targets.extend(session_target(&record.options)?);
    if targets.is_empty() {
        return Ok(ReserveOutcome::Unlimited);
    }
    let requested_tokens = input_tokens.saturating_add(output_tokens);
    let requested_cost_microusd = if targets.iter().any(|t| t.max_cost_microusd.is_some()) {
        let model = deps
            .router()
            .await
            .model_for_budget(record.options.provider.as_deref(), &record.options.model)
            .await?;
        let Some(pricing) = model.and_then(|model| model.pricing) else {
            return Ok(ReserveOutcome::Rejected(BudgetRejection::Unavailable(
                pricing_unavailable(&record.options.model),
            )));
        };
        match maximum_cost_microusd(input_tokens, output_tokens, &pricing) {
            Ok(cost) => cost,
            Err(reason) => {
                return Ok(ReserveOutcome::Rejected(BudgetRejection::Unavailable(
                    reason,
                )));
            }
        }
    } else {
        0
    };

    let id = uuid::Uuid::new_v4().to_string();
    LIVE.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id.clone());
    let mut reservation = BudgetReservation {
        id,
        held: Vec::new(),
        reserved_tokens: requested_tokens,
        reserved_cost_microusd: requested_cost_microusd,
    };
    loop {
        let mut refused = None;
        for target in &targets {
            let outcome = reserve_on(deps, target, &reservation).await;
            // An error may come after the write landed: release that one too.
            if !matches!(outcome, Ok(Some(_))) {
                reservation
                    .held
                    .push((target.scope, target.key.to_string()));
            }
            if !matches!(outcome, Ok(None)) {
                refused = Some(outcome);
                break;
            }
        }
        let Some(refused) = refused else {
            return Ok(ReserveOutcome::Reserved(reservation));
        };
        // The other ledger must not keep what this one refused, nor hold it
        // while this one waits.
        let released = release(deps, &reservation).await;
        reservation.held.clear();
        let refused = refused?;
        released?;
        if let Some(Refusal::Rejected(rejection)) = refused {
            // A stop that landed during this attempt's I/O is a cancellation,
            // not a budget failure.
            if deps.cancels.is_fired(&record.turn_id) {
                return Ok(ReserveOutcome::Cancelled);
            }
            return Ok(ReserveOutcome::Rejected(rejection));
        }
        tokio::time::sleep(RESERVE_POLL).await;
        if deps.cancels.is_fired(&record.turn_id) {
            return Ok(ReserveOutcome::Cancelled);
        }
    }
}

/// Reserve on one ledger: `Some` when it has no room or no longer exists.
async fn reserve_on(
    deps: &Deps,
    target: &Target<'_>,
    reservation: &BudgetReservation,
) -> Result<Option<Refusal>, HarnessError> {
    let _guard = deps.locks.guard(&lock_key(target.scope, target.key)).await;
    let Some(mut state) = load_state(deps, target.scope, target.key).await? else {
        if target.scope == LEDGER_SCOPE {
            return Ok(Some(Refusal::Rejected(BudgetRejection::Unavailable(
                format!(
                    "budget ledger {} no longer exists: the run it belonged to has ended",
                    target.key
                ),
            ))));
        }
        return Err(missing(target.key));
    };
    state.verify_limits(target)?;
    let recovered = state.recover_stranded(target.scope);
    let fits_once_settled = state.fits_once_settled(
        reservation.reserved_tokens,
        reservation.reserved_cost_microusd,
    );
    let slots_full = state
        .max_parallel
        .is_some_and(|max| state.open.len() >= max as usize);
    // What can never fit falls through to `reserve`, refused before it waits for a slot.
    let refusal = if slots_full && fits_once_settled {
        Some(Refusal::Busy)
    } else {
        match state.reserve(reservation) {
            Ok(()) => None,
            // shortcut: a session's own ledger still fails at once (a crash-leaked
            // reservation would hang its every later turn); wait there too if
            // parallel sub-agents need it.
            Err(_) if target.scope == LEDGER_SCOPE && fits_once_settled => Some(Refusal::Busy),
            Err(rejection) => Some(Refusal::Rejected(rejection)),
        }
    };
    if refusal.is_none() || recovered {
        save_state(deps, target.scope, &state).await?;
    }
    Ok(refusal)
}

/// Release a reservation when generation never reached the provider.
pub async fn release(deps: &Deps, reservation: &BudgetReservation) -> Result<(), HarnessError> {
    settle(deps, reservation, |state| state.release(reservation)).await
}

/// Replace a worst-case reservation with actual provider usage. Missing or
/// partial usage consumes the full reservation so a provider cannot silently
/// bypass the hard limit. `retried` is what the attempts the router retried
/// reported, charged on top.
pub async fn reconcile(
    deps: &Deps,
    reservation: &BudgetReservation,
    usage: Option<&Usage>,
    retried: Option<&Usage>,
) -> Result<(), HarnessError> {
    let (actual_tokens, actual_cost_microusd) = charge(reservation, usage, retried);
    settle(deps, reservation, |state| {
        state.reconcile(reservation, actual_tokens, actual_cost_microusd)
    })
    .await
}

/// Settle a send's reservation by how the send ended: a refusal that spent
/// nothing releases it (a sign-in, rate or context-size refusal, or a request
/// refused as invalid, such as a native JSON schema the provider will not
/// take, before any frame), anything else is charged.
pub async fn settle_send(
    deps: &Deps,
    reservation: &BudgetReservation,
    outcome: &crate::clients::router::ChatOutcome,
) -> Result<(), HarnessError> {
    if outcome.refused_before_generation() || outcome.refused_as_invalid() {
        return release(deps, reservation).await;
    }
    reconcile(
        deps,
        reservation,
        outcome.message.usage.as_ref(),
        outcome.retried_usage.as_ref(),
    )
    .await
}

/// The tokens and cost a settled send is charged.
fn charge(
    reservation: &BudgetReservation,
    usage: Option<&Usage>,
    retried: Option<&Usage>,
) -> (u64, u64) {
    let cost = |usage: Option<&Usage>| {
        usage
            .and_then(|usage| usage.cost_usd)
            .and_then(|cost| observed_cost_microusd(cost).ok())
    };
    let tokens = usage
        .and_then(|usage| match (usage.input, usage.output) {
            (Some(input), Some(output)) => Some(input.saturating_add(output)),
            _ => None,
        })
        .unwrap_or(reservation.reserved_tokens);
    let retried_tokens = retried.map_or(0, |usage| {
        usage
            .input
            .unwrap_or(0)
            .saturating_add(usage.output.unwrap_or(0))
    });
    (
        tokens.saturating_add(retried_tokens),
        cost(usage)
            .unwrap_or(reservation.reserved_cost_microusd)
            .saturating_add(cost(retried).unwrap_or(0)),
    )
}

/// Apply `change` once to every ledger the reservation holds: one that fails
/// must not strand the hold on the others. One that times out is tried once
/// more: left open, the hold fails the turn and is charged in full, and its
/// id makes a second settle of the same ledger change nothing. The error
/// names the ledgers left unsettled; the settled ones are not touched again.
async fn settle(
    deps: &Deps,
    reservation: &BudgetReservation,
    change: impl Fn(&mut BudgetState) -> bool,
) -> Result<(), HarnessError> {
    let mut failed = Vec::new();
    for (scope, key) in &reservation.held {
        let mut settled = update(deps, scope, key, &change).await;
        if settled.as_ref().is_err_and(crate::state::is_timeout) {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            settled = update(deps, scope, key, &change).await;
        }
        if let Err(error) = settled {
            failed.push(format!("{scope}/{key}: {error}"));
        }
    }
    if failed.is_empty() {
        return Ok(());
    }
    Err(HarnessError::State(format!(
        "budget ledgers left unsettled: {}",
        failed.join("; ")
    )))
}

/// A run ledger's totals, or `None` when it does not exist. Under the lock:
/// an objective's stranded reservations are charged before it is read.
pub async fn report(deps: &Deps, id: &str) -> Result<Option<BudgetReport>, HarnessError> {
    let _guard = deps.locks.guard(&lock_key(LEDGER_SCOPE, id)).await;
    let Some(mut state) = load_state(deps, LEDGER_SCOPE, id).await? else {
        return Ok(None);
    };
    if state.recover_stranded(LEDGER_SCOPE) {
        save_state(deps, LEDGER_SCOPE, &state).await?;
    }
    Ok(Some(state.report()))
}

/// Raise a run ledger's limits; `None` when it does not exist.
pub async fn raise(
    deps: &Deps,
    id: &str,
    max_total_tokens: Option<u64>,
    max_cost_usd: Option<f64>,
    max_parallel: Option<u32>,
) -> Result<Option<BudgetReport>, HarnessError> {
    if max_total_tokens.is_none() && max_cost_usd.is_none() && max_parallel.is_none() {
        return Err(HarnessError::InvalidRequest(
            "a raise needs max_total_tokens, max_cost_usd or max_parallel".into(),
        ));
    }
    check_max_parallel(id, max_parallel).map_err(HarnessError::InvalidRequest)?;
    // In stored units: $0.2500001 and $0.25 are the same cap.
    let max_cost_microusd = max_cost_usd.map(cost_limit_microusd).transpose()?;
    let _guard = deps.locks.guard(&lock_key(LEDGER_SCOPE, id)).await;
    let Some(mut state) = load_state(deps, LEDGER_SCOPE, id).await? else {
        return Ok(None);
    };
    state.raise(max_total_tokens, max_cost_microusd, max_parallel)?;
    state.recover_stranded(LEDGER_SCOPE);
    save_state(deps, LEDGER_SCOPE, &state).await?;
    Ok(Some(state.report()))
}

/// Delete a run ledger; `false` when there was none.
pub async fn delete_ledger(deps: &Deps, id: &str) -> Result<bool, HarnessError> {
    let _guard = deps.locks.guard(&lock_key(LEDGER_SCOPE, id)).await;
    if load_state(deps, LEDGER_SCOPE, id).await?.is_none() {
        return Ok(false);
    }
    let cfg = deps.cfg().await;
    crate::state::state_delete(&deps.iii, LEDGER_SCOPE, id, cfg.session_timeout_ms).await?;
    Ok(true)
}

pub async fn purge(
    deps: &Deps,
    root_session_id: &str,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    let _guard = deps
        .locks
        .guard(&lock_key(BUDGET_SCOPE, root_session_id))
        .await;
    crate::state::state_delete(&deps.iii, BUDGET_SCOPE, root_session_id, timeout_ms).await
}

fn session_target(options: &TurnOptions) -> Result<Option<Target<'_>>, HarnessError> {
    let Some(root) = options.budget_root_session_id.as_deref() else {
        return Ok(None);
    };
    Ok(Some(Target {
        scope: BUDGET_SCOPE,
        key: root,
        max_total_tokens: options.max_total_tokens,
        max_cost_microusd: options.max_cost_usd.map(cost_limit_microusd).transpose()?,
        max_parallel: None,
    }))
}

/// Validates the ledger's shape, the same rules as the per-session limits.
fn run_target(ledger: &BudgetLedger) -> Result<Target<'_>, HarnessError> {
    let chars = ledger.id.chars().count();
    if chars == 0 || chars > MAX_LEDGER_ID_CHARS {
        return Err(HarnessError::InvalidRequest(format!(
            "options.budget_ledger.id must be 1 to {MAX_LEDGER_ID_CHARS} characters"
        )));
    }
    check_max_parallel(&ledger.id, ledger.max_parallel).map_err(|reason| {
        HarnessError::InvalidRequest(format!("options.budget_ledger.{reason}"))
    })?;
    if ledger.max_total_tokens.is_none()
        && ledger.max_cost_usd.is_none()
        && ledger.max_parallel.is_none()
    {
        return Err(HarnessError::InvalidRequest(
            "options.budget_ledger needs max_total_tokens or max_cost_usd, or max_parallel on \
             an objective ledger"
                .into(),
        ));
    }
    if ledger.max_total_tokens == Some(0) {
        return Err(HarnessError::InvalidRequest(
            "max_total_tokens must be greater than zero".into(),
        ));
    }
    Ok(Target {
        scope: LEDGER_SCOPE,
        key: &ledger.id,
        max_total_tokens: ledger.max_total_tokens,
        max_cost_microusd: ledger.max_cost_usd.map(cost_limit_microusd).transpose()?,
        max_parallel: ledger.max_parallel,
    })
}

/// At least 1, and only on an objective ledger: a run's own ledger is not
/// shared across runs.
fn check_max_parallel(id: &str, max_parallel: Option<u32>) -> Result<(), String> {
    match max_parallel {
        Some(0) => Err("max_parallel must be at least 1".into()),
        Some(_) if !id.starts_with(OBJECTIVE_PREFIX) => Err(format!(
            "max_parallel is accepted only on an objective ledger (an id starting with \
             {OBJECTIVE_PREFIX}), not on {id}"
        )),
        _ => Ok(()),
    }
}

fn validate_options(options: &TurnOptions) -> Result<(), HarnessError> {
    if options.max_total_tokens == Some(0) {
        return Err(HarnessError::InvalidRequest(
            "max_total_tokens must be greater than zero".into(),
        ));
    }
    if let Some(cost) = options.max_cost_usd {
        cost_limit_microusd(cost)?;
    }
    Ok(())
}

fn cost_limit_microusd(cost_usd: f64) -> Result<u64, HarnessError> {
    if !cost_usd.is_finite() || cost_usd < 0.0 {
        return Err(HarnessError::InvalidRequest(
            "max_cost_usd must be a finite non-negative number".into(),
        ));
    }
    let scaled = cost_usd * MICRO_USD_PER_USD;
    if scaled > u64::MAX as f64 {
        return Err(HarnessError::InvalidRequest(
            "max_cost_usd is too large".into(),
        ));
    }
    Ok(scaled.floor() as u64)
}

fn observed_cost_microusd(cost_usd: f64) -> Result<u64, HarnessError> {
    if !cost_usd.is_finite() || cost_usd < 0.0 {
        return Err(HarnessError::State(
            "provider returned an invalid cost_usd".into(),
        ));
    }
    let scaled = cost_usd * MICRO_USD_PER_USD;
    if scaled > u64::MAX as f64 {
        return Err(HarnessError::State("provider cost_usd is too large".into()));
    }
    Ok(scaled.ceil() as u64)
}

fn maximum_cost_microusd(
    input_tokens: u64,
    output_tokens: u64,
    pricing: &Pricing,
) -> Result<u64, String> {
    let base_input_rate = pricing
        .input
        .filter(|rate| rate.is_finite() && *rate >= 0.0)
        .ok_or_else(|| "model catalog has no valid input pricing".to_string())?;
    let input_rate = [pricing.cache_read, pricing.cache_write]
        .into_iter()
        .flatten()
        .try_fold(None::<f64>, |maximum, rate| {
            if !rate.is_finite() || rate < 0.0 {
                return Err("model catalog contains invalid input pricing".to_string());
            }
            Ok(Some(maximum.map_or(rate, |current| current.max(rate))))
        })?
        .map_or(base_input_rate, |cached_rate| {
            base_input_rate.max(cached_rate)
        });
    let output_rate = pricing
        .output
        .filter(|rate| rate.is_finite() && *rate >= 0.0)
        .ok_or_else(|| "model catalog has no valid output pricing".to_string())?;

    // Catalog rates are USD per million tokens. Numerically, token * rate is
    // therefore already micro-USD.
    let cost = input_tokens as f64 * input_rate + output_tokens as f64 * output_rate;
    if !cost.is_finite() || cost > u64::MAX as f64 {
        return Err("model pricing produces an unrepresentable cost".into());
    }
    Ok(cost.ceil() as u64)
}

fn display_microusd(value: u64) -> String {
    format!("${:.6}", value as f64 / MICRO_USD_PER_USD)
}

fn missing(key: &str) -> HarnessError {
    HarnessError::State(format!("shared budget ledger {key} is missing"))
}

fn lock_key(scope: &str, key: &str) -> String {
    format!("{scope}:{key}")
}

/// Apply `change` to an existing ledger under its lock; a change that found
/// nothing to do (false) writes nothing.
async fn update(
    deps: &Deps,
    scope: &'static str,
    key: &str,
    change: impl FnOnce(&mut BudgetState) -> bool,
) -> Result<(), HarnessError> {
    let _guard = deps.locks.guard(&lock_key(scope, key)).await;
    let Some(mut state) = load_state(deps, scope, key).await? else {
        // The workflow worker deletes a run's ledger when the run ends, even
        // with generations in flight: nothing is left to settle there.
        if scope == LEDGER_SCOPE {
            return Ok(());
        }
        return Err(missing(key));
    };
    if !change(&mut state) {
        return Ok(());
    }
    save_state(deps, scope, &state).await
}

async fn load_state(
    deps: &Deps,
    scope: &str,
    key: &str,
) -> Result<Option<BudgetState>, HarnessError> {
    let cfg = deps.cfg().await;
    let value = crate::state::state_get(&deps.iii, scope, key, cfg.session_timeout_ms).await?;
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|error| HarnessError::State(format!("budget ledger parse: {error}")))
}

async fn save_state(deps: &Deps, scope: &str, state: &BudgetState) -> Result<(), HarnessError> {
    let cfg = deps.cfg().await;
    let value = serde_json::to_value(state)
        .map_err(|error| HarnessError::State(format!("budget ledger serialize: {error}")))?;
    crate::state::state_set(
        &deps.iii,
        scope,
        &state.root_session_id,
        value,
        cfg.session_timeout_ms,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(tokens: Option<u64>, cost_microusd: Option<u64>) -> BudgetState {
        BudgetState::new(&Target {
            scope: BUDGET_SCOPE,
            key: "root",
            max_total_tokens: tokens,
            max_cost_microusd: cost_microusd,
            max_parallel: None,
        })
    }

    fn hold(id: &str, tokens: u64, cost_microusd: u64) -> BudgetReservation {
        BudgetReservation {
            id: id.into(),
            held: vec![(BUDGET_SCOPE, "root".into())],
            reserved_tokens: tokens,
            reserved_cost_microusd: cost_microusd,
        }
    }

    #[test]
    fn concurrent_reservations_cannot_exceed_the_shared_limit() {
        let mut ledger = state(Some(100), Some(1_000));
        assert!(ledger.reserve(&hold("a", 60, 700)).is_ok());
        assert!(matches!(
            ledger.reserve(&hold("b", 41, 100)),
            Err(BudgetRejection::Exceeded(_))
        ));
        assert!(matches!(
            ledger.reserve(&hold("c", 20, 301)),
            Err(BudgetRejection::Exceeded(_))
        ));
    }

    #[test]
    fn reconciliation_replaces_reserved_with_actual_usage() {
        let mut ledger = state(Some(100), Some(1_000));
        let reservation = hold("a", 60, 700);
        ledger.reserve(&reservation).unwrap();
        ledger.reconcile(&reservation, 25, 300);
        assert_eq!(ledger.reserved_tokens, 0);
        assert_eq!(ledger.reserved_cost_microusd, 0);
        assert_eq!(ledger.used_tokens, 25);
        assert_eq!(ledger.used_cost_microusd, 300);
        assert!(ledger.reserve(&hold("b", 75, 700)).is_ok());
    }

    /// Prevents: a completion delivered twice charging its generation twice.
    #[test]
    fn settling_a_reservation_twice_charges_it_once() {
        let mut ledger = state(Some(100), Some(1_000));
        let reservation = hold("a", 60, 700);
        ledger.reserve(&reservation).unwrap();
        ledger.reconcile(&reservation, 25, 300);
        ledger.reconcile(&reservation, 25, 300);
        assert_eq!(
            (ledger.used_tokens, ledger.reserved_tokens),
            (25, 0),
            "tokens"
        );
        assert_eq!(
            (ledger.used_cost_microusd, ledger.reserved_cost_microusd),
            (300, 0),
            "cost"
        );
        assert!(ledger.open.is_empty());
    }

    #[test]
    fn a_release_after_a_reconcile_changes_nothing() {
        let mut ledger = state(Some(100), None);
        let (settled, other) = (hold("a", 30, 0), hold("b", 20, 0));
        ledger.reserve(&settled).unwrap();
        ledger.reserve(&other).unwrap();
        ledger.reconcile(&settled, 25, 0);
        ledger.release(&settled);
        // The other generation's hold stays whole.
        assert_eq!((ledger.used_tokens, ledger.reserved_tokens), (25, 20));
        assert_eq!(ledger.open.keys().collect::<Vec<_>>(), ["b"]);
    }

    /// Prevents: an upgrade failing every ledger row today's harness stored,
    /// or loosening its frozen limits.
    #[test]
    fn a_ledger_row_stored_before_open_reservations_still_parses() {
        let row = serde_json::json!({
            "root_session_id": "wf:r1",
            "max_total_tokens": 100,
            "used_tokens": 30,
            "reserved_tokens": 20,
            "max_cost_microusd": null,
            "used_cost_microusd": 0,
            "reserved_cost_microusd": 0
        });
        let ledger: BudgetState = serde_json::from_value(row).unwrap();
        assert!(ledger.open.is_empty());
        assert_eq!(
            (
                ledger.limits_rev,
                ledger.stranded_tokens,
                ledger.stranded_cost_microusd
            ),
            (0, 0, 0)
        );
        assert_eq!((ledger.used_tokens, ledger.reserved_tokens), (30, 20));
        let frozen = |tokens| Target {
            scope: LEDGER_SCOPE,
            key: "wf:r1",
            max_total_tokens: Some(tokens),
            max_cost_microusd: None,
            max_parallel: None,
        };
        assert!(ledger.verify_limits(&frozen(100)).is_ok());
        assert!(ledger.verify_limits(&frozen(50)).is_err());
    }

    /// Prevents: a send charging its final attempt alone when the router
    /// retried one that reported usage.
    #[test]
    fn the_usage_of_a_retried_attempt_is_charged_on_top() {
        let reservation = hold("a", 60, 700_000);
        let usage = |input, output, cost_usd| Usage {
            input,
            output,
            cost_usd,
            ..Usage::default()
        };
        let done = usage(Some(20), Some(5), Some(0.5));
        let retried = usage(Some(20), None, Some(0.25));
        assert_eq!(charge(&reservation, Some(&done), None), (25, 500_000));
        assert_eq!(
            charge(&reservation, Some(&done), Some(&retried)),
            (45, 750_000)
        );
        // A final attempt with no usage still costs the whole reservation.
        assert_eq!(charge(&reservation, None, Some(&retried)), (80, 950_000));
    }

    #[test]
    fn pricing_reserves_the_most_expensive_input_class() {
        let pricing = Pricing {
            input: Some(2.0),
            output: Some(10.0),
            cache_read: Some(0.2),
            cache_write: Some(2.5),
        };
        assert_eq!(maximum_cost_microusd(1_000, 100, &pricing), Ok(3_500));
    }

    #[test]
    fn pricing_fails_closed_without_uncached_input_or_output_rates() {
        let no_input = Pricing {
            cache_read: Some(0.2),
            output: Some(10.0),
            ..Pricing::default()
        };
        assert!(
            maximum_cost_microusd(1_000, 100, &no_input)
                .unwrap_err()
                .contains("input pricing")
        );

        let no_output = Pricing {
            input: Some(2.0),
            ..Pricing::default()
        };
        assert!(
            maximum_cost_microusd(1_000, 100, &no_output)
                .unwrap_err()
                .contains("output pricing")
        );
    }

    #[test]
    fn configured_cost_rounds_down_and_observed_cost_rounds_up() {
        assert_eq!(cost_limit_microusd(0.000_001_9), Ok(1));
        assert_eq!(observed_cost_microusd(0.000_001_1), Ok(2));
    }

    fn invocation(worker: Option<&str>, activation: bool) -> iii_sdk::InvocationCtx {
        iii_sdk::InvocationCtx {
            function_id: "harness::send".into(),
            invocation_id: "i".into(),
            caller: Some(iii_sdk::Caller {
                worker_name: worker.map(str::to_string),
                ..Default::default()
            }),
            activation: activation.then(|| iii_sdk::Activation {
                observer_id: "o".into(),
                activation_id: None,
            }),
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        }
    }

    #[test]
    fn only_the_workflow_workers_own_call_may_use_ledgers() {
        assert!(caller_may_use_ledgers(Some(&invocation(
            Some("workflow"),
            false
        ))));
        assert!(!caller_may_use_ledgers(Some(&invocation(
            Some("harness"),
            false
        ))));
        assert!(!caller_may_use_ledgers(Some(&invocation(None, false))));
        assert!(!caller_may_use_ledgers(Some(&invocation(
            Some("workflow"),
            true
        ))));
        let mut no_caller = invocation(Some("workflow"), false);
        no_caller.caller = None;
        assert!(!caller_may_use_ledgers(Some(&no_caller)));
        assert!(!caller_may_use_ledgers(None));
    }

    #[test]
    fn a_ledger_report_has_every_amount_and_nulls_an_uncapped_one() {
        let mut ledger = state(Some(100), None);
        ledger.used_tokens = 30;
        ledger.reserved_tokens = 20;
        ledger.used_cost_microusd = 1_500_000;
        let report = serde_json::to_value(ledger.report()).unwrap();
        assert_eq!(
            report,
            serde_json::json!({
                "id": "root",
                "tokens": {"total": 100, "used": 30, "reserved": 20, "remaining": 50},
                "cost_usd": {"total": null, "used": 1.5, "reserved": 0.0, "remaining": null},
                "stranded": {"tokens": 0, "cost_usd": 0.0},
            })
        );
    }

    /// Prevents: an upgrade changing the JSON a send carries or a ledger row
    /// and report hold for a ledger without max_parallel.
    #[test]
    fn a_send_and_a_row_without_max_parallel_keep_todays_json() {
        let send = serde_json::json!({"id": "wf:r1", "max_total_tokens": 100});
        let ledger: BudgetLedger = serde_json::from_value(send.clone()).unwrap();
        assert_eq!(ledger.max_parallel, None);
        assert_eq!(serde_json::to_value(&ledger).unwrap(), send);

        let row = serde_json::json!({
            "root_session_id": "wfo:o1",
            "max_total_tokens": 100,
            "used_tokens": 30,
            "reserved_tokens": 0,
            "max_cost_microusd": null,
            "used_cost_microusd": 0,
            "reserved_cost_microusd": 0
        });
        let stored: BudgetState = serde_json::from_value(row).unwrap();
        assert_eq!(stored.max_parallel, None);
        let saved = serde_json::to_value(&stored).unwrap();
        assert!(saved.get("max_parallel").is_none(), "{saved}");
        let report = serde_json::to_value(state(Some(100), None).report()).unwrap();
        assert!(
            report.get("max_parallel").is_none() && report.get("open").is_none(),
            "{report}"
        );
    }

    #[test]
    fn a_run_ledger_needs_a_bounded_id_and_a_limit() {
        let ledger = |id: &str, tokens, cost| BudgetLedger {
            id: id.into(),
            max_total_tokens: tokens,
            max_cost_usd: cost,
            max_parallel: None,
        };
        for (bad, text) in [
            (ledger("", Some(1), None), "1 to 128 characters"),
            (
                ledger(&"x".repeat(129), Some(1), None),
                "1 to 128 characters",
            ),
            (
                ledger("wf:r", None, None),
                "needs max_total_tokens or max_cost_usd",
            ),
            (ledger("wf:r", Some(0), None), "greater than zero"),
            (ledger("wf:r", None, Some(-1.0)), "finite non-negative"),
        ] {
            let error = run_target(&bad).err().unwrap().to_string();
            assert!(error.contains(text), "{error}");
        }
        let longest = ledger(&"x".repeat(128), None, Some(1.5));
        let target = run_target(&longest).unwrap();
        assert_eq!(target.scope, LEDGER_SCOPE);
        assert_eq!(target.max_cost_microusd, Some(1_500_000));
    }
}
