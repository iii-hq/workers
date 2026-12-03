//! A run's token and cost ceiling (MOT-6023). Every node send of a run with a
//! ceiling joins one harness budget ledger, `wf:<run id>`, which the harness
//! creates on the first join and checks before each generation, sub-agents
//! included. A node whose turn ends on that budget stops the run.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    error::WorkflowError,
    functions::Deps,
    types::{NodeState, WorkflowRunRecord},
};

/// `failure.code` of a harness turn stopped by its budget.
pub const EXCEEDED_CODE: &str = "harness.budget_exceeded";
/// Starts the error of a node whose turn ended on the run budget.
pub const EXCEEDED_PREFIX: &str = "run budget exceeded: ";
const READ_TIMEOUT_MS: u64 = 5_000;
/// Functions a node of a capped run may never call: a nested run or a session
/// it sends to would spend outside the ledger.
const DENIED: [&str; 2] = ["workflow::start", "harness::send"];

/// The limits of `workflow::start`, stored on the run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunBudget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
}

/// Tokens of the run's ledger, as `harness::budget::get` reports them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TokenAmounts {
    /// The limit; `null` without `max_total_tokens`.
    pub total: Option<u64>,
    pub used: u64,
    /// Held by generations in flight: each reserves its worst case.
    pub reserved: u64,
    /// `total - used - reserved`, at least 0; `null` without a limit.
    pub remaining: Option<u64>,
}

/// US dollars of the run's ledger, as `harness::budget::get` reports them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CostAmounts {
    /// The limit; `null` without `max_cost_usd`.
    pub total: Option<f64>,
    pub used: f64,
    /// Held by generations in flight: each reserves its worst case.
    pub reserved: f64,
    /// `total - used - reserved`, at least 0; `null` without a limit.
    pub remaining: Option<f64>,
}

/// A `harness::budget::get` reply.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Ledger {
    pub tokens: TokenAmounts,
    pub cost_usd: CostAmounts,
}

/// `workflow::status` `budget`: the run's limits and its ledger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BudgetStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
    /// Omitted before the first node send, or when the ledger read failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<TokenAmounts>,
    /// Omitted with `tokens`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<CostAmounts>,
}

pub fn ledger_id(run_id: &str) -> String {
    format!("wf:{run_id}")
}

/// Join a node's opening send to the run's ledger, and deny the calls that would
/// spend outside it. Nothing for a run without a ceiling. Pure.
pub fn apply_to_send(payload: &mut Value, record: &WorkflowRunRecord) {
    let Some(budget) = &record.budget else {
        return;
    };
    let mut ledger = json!(budget);
    ledger["id"] = json!(ledger_id(&record.run_id));
    payload["options"]["budget_ledger"] = ledger;
    // The harness evaluates `allow && !deny`, so this wins over any allow.
    if let Some(deny) = payload["options"]["functions"]
        .as_object_mut()
        .map(|policy| policy.entry("deny").or_insert_with(|| json!([])))
        .and_then(Value::as_array_mut)
    {
        for id in DENIED {
            if !deny.iter().any(|v| v.as_str() == Some(id)) {
                deny.push(json!(id));
            }
        }
    }
}

/// The first node whose turn ended on the run budget, and its error. Pure.
pub fn exceeded(record: &WorkflowRunRecord) -> Option<(&str, &str)> {
    record.budget.as_ref()?;
    record.nodes.iter().find_map(|(uid, cp)| {
        let error = cp.result_error.as_deref()?;
        (cp.state == NodeState::Failed && error.starts_with(EXCEEDED_PREFIX))
            .then_some((uid.as_str(), error))
    })
}

/// The run's ledger; `None` when it does not exist yet or the read failed.
pub async fn read(deps: &Deps, run_id: &str) -> Option<Ledger> {
    let reply = deps
        .iii
        .call(iii_sdk::CallRequest {
            function_id: "harness::budget::get".into(),
            payload: json!({ "id": ledger_id(run_id) }),
            action: None,
            timeout_ms: Some(READ_TIMEOUT_MS),
        })
        .await
        .inspect_err(|error| tracing::warn!(run_id, %error, "harness::budget::get failed"))
        .ok()?;
    serde_json::from_value(reply).ok()
}

/// The `result_error` of a run that a node's budget failure ended: the limits,
/// what the ledger used of each, and the node's error.
pub async fn run_error(deps: &Deps, record: &WorkflowRunRecord) -> Option<String> {
    let (uid, error) = exceeded(record)?;
    let budget = record.budget.as_ref()?;
    let ledger = read(deps, &record.run_id).await;
    Some(error_text(budget, ledger.as_ref(), uid, error))
}

/// See [`run_error`]. Pure.
fn error_text(budget: &RunBudget, ledger: Option<&Ledger>, uid: &str, error: &str) -> String {
    let mut limits = Vec::new();
    if let Some(max) = budget.max_total_tokens {
        limits.push(match ledger {
            Some(l) => format!("max_total_tokens {max} (used {})", l.tokens.used),
            None => format!("max_total_tokens {max}"),
        });
    }
    if let Some(max) = budget.max_cost_usd {
        limits.push(match ledger {
            Some(l) => format!("max_cost_usd {max} (used {})", l.cost_usd.used),
            None => format!("max_cost_usd {max}"),
        });
    }
    let node = error.strip_prefix(EXCEEDED_PREFIX).unwrap_or(error);
    format!(
        "{EXCEEDED_PREFIX}{}; node '{uid}': {node}",
        limits.join(", ")
    )
}

/// Refuse a capped run on a harness that would not enforce it: an older one
/// drops the unknown `budget_ledger` option, and one that does not trust this
/// worker's name refuses every join.
pub async fn probe(deps: &Deps) -> Result<(), WorkflowError> {
    delete_ledger(deps, "wf:probe").await.map_err(|e| {
        WorkflowError::InvalidDef(format!(
            "this run has a budget, but the harness refused or lacks budget ledgers ({e}): \
                 update the harness worker, or drop max_total_tokens and max_cost_usd"
        ))
    })
}

/// Delete the run's ledger, with the run.
pub async fn delete(deps: &Deps, run_id: &str) -> Result<(), WorkflowError> {
    delete_ledger(deps, &ledger_id(run_id))
        .await
        .map_err(|e| WorkflowError::Call(format!("harness::budget::delete: {e}")))
}

async fn delete_ledger(deps: &Deps, id: &str) -> Result<(), iii_sdk::Error> {
    let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
    deps.iii
        .call(iii_sdk::CallRequest {
            function_id: "harness::budget::delete".into(),
            payload: json!({ "id": id }),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
        .map(drop)
}

/// `workflow::status` `budget`. Pure.
pub fn status(budget: &RunBudget, ledger: Option<Ledger>) -> BudgetStatus {
    let (tokens, cost_usd) = ledger.map(|l| (l.tokens, l.cost_usd)).unzip();
    BudgetStatus {
        max_total_tokens: budget.max_total_tokens,
        max_cost_usd: budget.max_cost_usd,
        tokens,
        cost_usd,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply() -> Value {
        json!({"id": "wf:r_abc",
               "tokens": {"total": 200000, "used": 187344, "reserved": 0, "remaining": 12656},
               "cost_usd": {"total": 1.5, "used": 0.92, "reserved": 0.0, "remaining": 0.58}})
    }

    fn both() -> RunBudget {
        RunBudget {
            max_total_tokens: Some(200000),
            max_cost_usd: Some(1.5),
        }
    }

    #[test]
    fn status_shows_the_limits_and_the_ledger() {
        let ledger: Ledger = serde_json::from_value(reply()).expect("ledger");
        assert_eq!(
            json!(status(&both(), Some(ledger))),
            json!({"max_total_tokens": 200000, "max_cost_usd": 1.5,
                   "tokens": {"total": 200000, "used": 187344, "reserved": 0, "remaining": 12656},
                   "cost_usd": {"total": 1.5, "used": 0.92, "reserved": 0.0, "remaining": 0.58}})
        );
        // No ledger yet, or an unreadable one: the limits only.
        let tokens = RunBudget {
            max_total_tokens: Some(1000),
            max_cost_usd: None,
        };
        assert_eq!(
            json!(status(&tokens, None)),
            json!({"max_total_tokens": 1000})
        );
        // A dimension without a cap reads null.
        let mut uncapped = reply();
        uncapped["cost_usd"]["total"] = Value::Null;
        uncapped["cost_usd"]["remaining"] = Value::Null;
        let ledger: Ledger = serde_json::from_value(uncapped).expect("ledger");
        assert_eq!(ledger.cost_usd.total, None);
    }

    #[test]
    fn the_run_error_names_each_limit_and_the_node() {
        let node = "run budget exceeded: generation requires up to 24000 tokens, but only 12656 \
                    remain in the shared 200000-token budget";
        let ledger: Ledger = serde_json::from_value(reply()).expect("ledger");
        assert_eq!(
            error_text(&both(), Some(&ledger), "review#2", node),
            "run budget exceeded: max_total_tokens 200000 (used 187344), max_cost_usd 1.5 \
             (used 0.92); node 'review#2': generation requires up to 24000 tokens, but only \
             12656 remain in the shared 200000-token budget"
        );
        let cost = RunBudget {
            max_total_tokens: None,
            max_cost_usd: Some(1.5),
        };
        assert!(
            error_text(&cost, None, "a", node)
                .starts_with("run budget exceeded: max_cost_usd 1.5; node 'a': generation")
        );
    }

    #[test]
    fn exceeded_needs_a_ceiling_and_a_failed_node() {
        let mut record: WorkflowRunRecord = serde_json::from_value(json!({
            "run_id": "r", "step": 0, "status": "awaiting_nodes", "def_ref": "r",
            "input": {}, "created_at": 0, "updated_at": 0,
            "nodes": {
                "a": {"state": "done"},
                "b": {"state": "failed", "result_error": "boom"},
                "c": {"state": "cancelled", "result_error": "run budget exceeded: x"},
                "d": {"state": "failed", "result_error": "run budget exceeded: y"}
            }
        }))
        .expect("record");
        assert_eq!(exceeded(&record), None);
        record.budget = Some(both());
        assert_eq!(exceeded(&record), Some(("d", "run budget exceeded: y")));
    }
}
