//! `harness::budget::get` and `harness::budget::delete`: read and remove a
//! run's shared budget ledger, the one `harness::send`'s
//! `options.budget_ledger` joins (`crate::budget`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;

pub const GET_ID: &str = "harness::budget::get";
pub const GET_DESC: &str = "Read a shared budget ledger by id: its total, used, reserved and remaining tokens \
     and USD (total and remaining are null for a dimension without a cap). Null when the ledger \
     does not exist.";

pub const DELETE_ID: &str = "harness::budget::delete";
pub const DELETE_DESC: &str = "Internal control-plane: delete a shared budget ledger by id. Reserved for the \
     workflow worker, which deletes a run's ledger when it collects the run.";

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BudgetLedgerRequest {
    /// The ledger id `options.budget_ledger.id` named.
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BudgetReport {
    pub id: String,
    pub tokens: TokenAmounts,
    pub cost_usd: CostAmounts,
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

/// Restricted: ledgers are created on first join, so a delete resets the
/// meter.
pub async fn delete(deps: &Deps, req: BudgetLedgerRequest) -> Result<DeleteAck, HarnessError> {
    crate::budget::require_ledger_caller(DELETE_ID, true)?;
    Ok(DeleteAck {
        deleted: crate::budget::delete_ledger(deps, &req.id).await?,
    })
}
