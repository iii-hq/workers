//! `harness::budget::get`, `harness::budget::raise` and
//! `harness::budget::delete`: read, raise and remove a shared budget ledger,
//! the one `harness::send`'s `options.budget_ledger` joins (`crate::budget`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;

pub const GET_ID: &str = "harness::budget::get";
pub const GET_DESC: &str = "Read a shared budget ledger by id: its total, used, reserved and remaining tokens \
     and USD (total and remaining are null for a dimension without a cap), what reservations \
     stranded by a harness restart or open six hours were charged in full, its max_parallel limit (absent without \
     one) and, on an objective ledger, how many generations are open. Null when the ledger does \
     not exist.";

pub const RAISE_ID: &str = "harness::budget::raise";
pub const RAISE_DESC: &str = "Internal control-plane: raise a shared budget ledger's max_total_tokens and/or \
     max_cost_usd, or set an objective ledger's max_parallel. A token or USD value must be at \
     least the stored one and its dimension already capped; max_parallel may be any value of at \
     least 1. Reserved for the workflow worker. Returns the ledger, or null when it does not exist.";

pub const DELETE_ID: &str = "harness::budget::delete";
pub const DELETE_DESC: &str = "Internal control-plane: delete a shared budget ledger by id. Reserved for the \
     workflow worker, which deletes a run's ledger when it collects the run.";

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BudgetLedgerRequest {
    /// The ledger id `options.budget_ledger.id` named.
    pub id: String,
}

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BudgetRaiseRequest {
    /// The ledger id `options.budget_ledger.id` named.
    pub id: String,
    /// The new token cap: at least the stored one.
    #[serde(default)]
    pub max_total_tokens: Option<u64>,
    /// The new USD cap: at least the stored one, compared in whole
    /// micro-dollars rounded down.
    #[serde(default)]
    pub max_cost_usd: Option<f64>,
    /// The new limit of generations in flight at once, up or down; objective
    /// (`wfo:`) ledgers only, also one created without it.
    #[serde(default)]
    #[schemars(range(min = 1))]
    pub max_parallel: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BudgetReport {
    pub id: String,
    pub tokens: TokenAmounts,
    pub cost_usd: CostAmounts,
    pub stranded: StrandedAmounts,
    /// The limit of generations in flight at once; absent without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_parallel: Option<u32>,
    /// Generations in flight now (open reservations); objective (`wfo:`)
    /// ledgers only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<usize>,
}

/// `remaining = max(0, total - used - reserved)`; `total` and `remaining`
/// are null without a token cap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TokenAmounts {
    pub total: Option<u64>,
    pub used: u64,
    pub reserved: u64,
    pub remaining: Option<u64>,
}

/// USD amounts, as [`TokenAmounts`]; null without a cost cap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CostAmounts {
    pub total: Option<f64>,
    pub used: f64,
    pub reserved: f64,
    pub remaining: Option<f64>,
}

/// The worst case charged for generations a harness restart cut off, or
/// whose reservation stayed open six hours, already inside `used`: an upper
/// bound, not observed usage. Objective (`wfo:`) ledgers only; zero on the
/// others.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StrandedAmounts {
    pub tokens: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DeleteAck {
    /// False when there was no such ledger.
    pub deleted: bool,
}

pub async fn get(
    deps: &Deps,
    req: BudgetLedgerRequest,
) -> Result<Option<BudgetReport>, HarnessError> {
    crate::budget::report(deps, &req.id).await
}

/// Restricted: a raise lets a capped objective spend more.
pub async fn raise(
    deps: &Deps,
    req: BudgetRaiseRequest,
) -> Result<Option<BudgetReport>, HarnessError> {
    crate::budget::require_ledger_caller(RAISE_ID, true)?;
    crate::budget::raise(
        deps,
        &req.id,
        req.max_total_tokens,
        req.max_cost_usd,
        req.max_parallel,
    )
    .await
}

/// Restricted: ledgers are created on first join, so a delete resets the
/// meter.
pub async fn delete(deps: &Deps, req: BudgetLedgerRequest) -> Result<DeleteAck, HarnessError> {
    crate::budget::require_ledger_caller(DELETE_ID, true)?;
    Ok(DeleteAck {
        deleted: crate::budget::delete_ledger(deps, &req.id).await?,
    })
}
