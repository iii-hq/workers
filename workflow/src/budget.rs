//! A run's token and cost ceiling (MOT-6023). Every node send of a run with a
//! ceiling joins one harness budget ledger, `wf:<run id>`, which the harness
//! creates on the first join and checks before each generation, sub-agents
//! included. A node whose turn ends on that budget stops the run. A run that
//! names an objective (MOT-6192) joins `wfo:<objective>` instead, which every
//! run of the objective shares and which is never deleted with a run.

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
const RAISE_ID: &str = "harness::budget::raise";
/// Functions a node of a capped run may never call: a nested run or a session
/// it sends to would spend outside the ledger, and a raise lifts a limit a
/// person set.
const DENIED: [&str; 3] = [
    "workflow::start",
    "harness::send",
    "workflow::objective::raise",
];

/// The limits of `workflow::start`, stored on the run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunBudget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
    /// The objective whose ledger, `wfo:<objective>`, the run joins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub objective: Option<String>,
    /// With an objective: generations in flight at once across its runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_parallel: Option<u32>,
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

/// The worst case charged for generations a harness restart cut off or that
/// stayed open six hours, already inside `used`. Objective ledgers only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StrandedAmounts {
    pub tokens: u64,
    pub cost_usd: f64,
}

/// A `harness::budget::get` reply.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Ledger {
    pub tokens: TokenAmounts,
    pub cost_usd: CostAmounts,
    /// Absent from a harness older than objective ledgers.
    #[serde(default)]
    pub stranded: Option<StrandedAmounts>,
    /// Absent without a limit, and from a harness older than `max_parallel`.
    #[serde(default)]
    pub max_parallel: Option<u32>,
    /// Generations in flight; objective ledgers only.
    #[serde(default)]
    pub open: Option<u64>,
}

/// `workflow::status` `budget`: the run's limits and its ledger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BudgetStatus {
    /// The objective the run joined; omitted for a run's own budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub objective: Option<String>,
    /// With an objective, its ledger's limits once read: a raise shows here.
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
    /// With an objective: what harness restarts charged, inside `used`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stranded: Option<StrandedAmounts>,
    /// With an objective: generations in flight at once across its runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_parallel: Option<u32>,
    /// With an objective, once its ledger is read: generations in flight now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<u64>,
}

/// The ledger of an objective, which outlives its runs.
pub fn objective_ledger_id(objective: &str) -> String {
    format!("wfo:{objective}")
}

/// The run's ledger: its objective's, else its own `wf:<run_id>`.
pub fn ledger_id(record: &WorkflowRunRecord) -> String {
    match record.budget.as_ref().and_then(|b| b.objective.as_deref()) {
        Some(objective) => objective_ledger_id(objective),
        None => format!("wf:{}", record.run_id),
    }
}

/// `objective`: 1 to 100 characters of `[A-Za-z0-9._:-]`. Pure.
pub fn check_objective(objective: &str) -> Result<(), String> {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "._:-".contains(c);
    if (1..=100).contains(&objective.len()) && objective.chars().all(allowed) {
        return Ok(());
    }
    Err(format!(
        "`objective` must be 1 to 100 characters of A-Z, a-z, 0-9, `.`, `_`, `:` and `-`, not \
         {objective:?}"
    ))
}

/// The micro-dollars the harness stores for a USD limit: it floors them.
fn floored_microusd(usd: f64) -> u64 {
    (usd * 1_000_000.0).floor() as u64
}

/// Check a start that names an objective against its ledger, and give the run
/// the ledger's limits. `Err` refuses the start. Pure.
pub fn join(budget: &mut RunBudget, ledger: Option<&Ledger>) -> Result<(), String> {
    let objective = budget.objective.as_deref().unwrap_or_default();
    let Some(ledger) = ledger else {
        if budget.max_total_tokens.is_none()
            && budget.max_cost_usd.is_none()
            && budget.max_parallel.is_none()
        {
            return Err(format!(
                "objective `{objective}` has no budget yet: its first run needs \
                 max_total_tokens, max_cost_usd or max_parallel"
            ));
        }
        return Ok(());
    };
    let (tokens, cost) = (&ledger.tokens, &ledger.cost_usd);
    // The report divides the stored micro-dollars, so rounding gets them back.
    let stored_microusd = cost.total.map(|usd| (usd * 1_000_000.0).round() as u64);
    let other_tokens = budget
        .max_total_tokens
        .is_some_and(|t| Some(t) != tokens.total);
    let other_cost = budget
        .max_cost_usd
        .is_some_and(|usd| Some(floored_microusd(usd)) != stored_microusd);
    let other_parallel = budget
        .max_parallel
        .is_some_and(|p| Some(p) != ledger.max_parallel);
    if other_tokens || other_cost || other_parallel {
        let mut limits = Vec::new();
        let mut used = Vec::new();
        if let Some(total) = tokens.total {
            limits.push(format!("max_total_tokens {total}"));
            used.push(format!("{} tokens", tokens.used));
        }
        if let Some(total) = cost.total {
            limits.push(format!("max_cost_usd {total}"));
            used.push(format!("${}", cost.used));
        }
        if let Some(max) = ledger.max_parallel {
            limits.push(format!("max_parallel {max}"));
        }
        let used = if used.is_empty() {
            String::new()
        } else {
            format!(", {} used", used.join(" and "))
        };
        return Err(format!(
            "objective `{objective}` has a budget of {}{used}; a start cannot change it: omit \
             the limits, or raise it with workflow::objective::raise",
            limits.join(" and "),
        ));
    }
    let reserved = |held: bool, amount: String| {
        if held {
            format!(", {amount} reserved")
        } else {
            String::new()
        }
    };
    if let (Some(total), Some(0)) = (tokens.total, tokens.remaining) {
        return Err(format!(
            "objective `{objective}` is spent: {} of {total} tokens used{}",
            tokens.used,
            reserved(tokens.reserved > 0, tokens.reserved.to_string())
        ));
    }
    if let (Some(total), Some(remaining)) = (cost.total, cost.remaining)
        && remaining <= 0.0
    {
        return Err(format!(
            "objective `{objective}` is spent: ${} of ${total} used{}",
            cost.used,
            reserved(cost.reserved > 0.0, format!("${}", cost.reserved))
        ));
    }
    budget.max_total_tokens = tokens.total;
    budget.max_parallel = ledger.max_parallel;
    // Half a micro-dollar up: the float the report gives can floor one below
    // the stored value, and the harness refuses a join whose limits differ.
    budget.max_cost_usd = budget
        .max_cost_usd
        .or(stored_microusd.map(|m| (m as f64 + 0.5) / 1_000_000.0));
    Ok(())
}

/// Join a node's opening send to the run's ledger, and deny the calls that would
/// spend outside it. Nothing for a run without a ceiling. Pure.
pub fn apply_to_send(payload: &mut Value, record: &WorkflowRunRecord) {
    let Some(budget) = &record.budget else {
        return;
    };
    // Built field by field: the harness refuses a field its `BudgetLedger` does
    // not know, and `objective` is not one.
    let mut ledger = json!({ "id": ledger_id(record) });
    if let Some(max) = budget.max_total_tokens {
        ledger["max_total_tokens"] = json!(max);
    }
    if let Some(max) = budget.max_cost_usd {
        ledger["max_cost_usd"] = json!(max);
    }
    if let Some(max) = budget.max_parallel {
        ledger["max_parallel"] = json!(max);
    }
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

/// A ledger by id; `Ok(None)` when it does not exist.
async fn get(deps: &Deps, id: &str) -> Result<Option<Ledger>, String> {
    let reply = deps
        .iii
        .call(iii_sdk::CallRequest {
            function_id: "harness::budget::get".into(),
            payload: json!({ "id": id }),
            action: None,
            timeout_ms: Some(READ_TIMEOUT_MS),
        })
        .await
        .map_err(|e| e.to_string())?;
    serde_json::from_value(reply).map_err(|e| e.to_string())
}

/// The run's ledger; `None` when it does not exist yet or the read failed.
pub async fn read(deps: &Deps, record: &WorkflowRunRecord) -> Option<Ledger> {
    let id = ledger_id(record);
    get(deps, &id)
        .await
        .inspect_err(|error| tracing::warn!(%id, %error, "harness::budget::get failed"))
        .ok()
        .flatten()
}

/// The `result_error` of a run that a node's budget failure ended: the limits,
/// what the ledger used of each, and the node's error.
pub async fn run_error(deps: &Deps, record: &WorkflowRunRecord) -> Option<String> {
    let (uid, error) = exceeded(record)?;
    let budget = record.budget.as_ref()?;
    let ledger = read(deps, record).await;
    Some(error_text(budget, ledger.as_ref(), uid, error))
}

/// See [`run_error`]. Pure.
fn error_text(budget: &RunBudget, ledger: Option<&Ledger>, uid: &str, error: &str) -> String {
    // As in `status`: an objective's limits are its ledger's, raised or not.
    let (tokens, usd) = match (&budget.objective, ledger) {
        (Some(_), Some(l)) => (l.tokens.total, l.cost_usd.total),
        _ => (budget.max_total_tokens, budget.max_cost_usd),
    };
    let mut limits = Vec::new();
    if let Some(max) = tokens {
        limits.push(match ledger {
            Some(l) => format!("max_total_tokens {max} (used {})", l.tokens.used),
            None => format!("max_total_tokens {max}"),
        });
    }
    if let Some(max) = usd {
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
/// With an objective, a harness without `harness::budget::raise` is refused too:
/// nothing could raise the objective's limits.
pub async fn probe(deps: &Deps, objective: bool) -> Result<(), WorkflowError> {
    ledger_call(deps, "harness::budget::delete", json!({ "id": "wf:probe" }))
        .await
        .map_err(|e| {
            WorkflowError::InvalidDef(format!(
                "this run has a budget, but the harness refused or lacks budget ledgers ({e}): \
                 update the harness worker, or drop max_total_tokens and max_cost_usd"
            ))
        })?;
    if !objective {
        return Ok(());
    }
    // The probe ledger was just deleted: the harness answers null.
    let raise = json!({ "id": "wf:probe", "max_total_tokens": 1 });
    ledger_call(deps, RAISE_ID, raise)
        .await
        .map(drop)
        .map_err(|e| {
            WorkflowError::InvalidDef(format!(
                "this run names an objective, but the harness refused or lacks {RAISE_ID} ({e}): \
             update the harness worker, or drop `objective`"
            ))
        })
}

/// Read an objective's ledger, check the start against it and give the run its
/// limits (see [`join`]). Nothing without an objective. The run's budget status
/// when the ledger exists.
pub async fn join_objective(
    deps: &Deps,
    budget: &mut RunBudget,
) -> Result<Option<BudgetStatus>, WorkflowError> {
    let Some(objective) = budget.objective.clone() else {
        return Ok(None);
    };
    let ledger = get(deps, &objective_ledger_id(&objective))
        .await
        .map_err(|e| {
            WorkflowError::Call(format!(
                "harness::budget::get of objective `{objective}`: {e}"
            ))
        })?;
    join(budget, ledger.as_ref()).map_err(WorkflowError::InvalidDef)?;
    Ok(ledger.map(|ledger| status(budget, Some(ledger))))
}

/// Delete the run's ledger, with the run. An objective's outlives its runs.
pub async fn delete(deps: &Deps, record: &WorkflowRunRecord) -> Result<(), WorkflowError> {
    if record
        .budget
        .as_ref()
        .is_some_and(|b| b.objective.is_some())
    {
        return Ok(());
    }
    ledger_call(
        deps,
        "harness::budget::delete",
        json!({ "id": ledger_id(record) }),
    )
    .await
    .map(drop)
    .map_err(|e| WorkflowError::Call(format!("harness::budget::delete: {e}")))
}

/// Raise an objective's limits; `Ok(None)` when it does not exist.
pub async fn raise(
    deps: &Deps,
    objective: &str,
    max_total_tokens: Option<u64>,
    max_cost_usd: Option<f64>,
    max_parallel: Option<u32>,
) -> Result<Option<Ledger>, String> {
    let mut payload = json!({
        "id": objective_ledger_id(objective),
        "max_total_tokens": max_total_tokens,
        "max_cost_usd": max_cost_usd,
    });
    if let Some(max) = max_parallel {
        payload["max_parallel"] = json!(max);
    }
    let reply = ledger_call(deps, RAISE_ID, payload)
        .await
        .map_err(|e| e.to_string())?;
    serde_json::from_value(reply).map_err(|e| e.to_string())
}

async fn ledger_call(
    deps: &Deps,
    function_id: &str,
    payload: Value,
) -> Result<Value, iii_sdk::Error> {
    let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
    deps.iii
        .call(iii_sdk::CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
}

/// `workflow::status` `budget`. Pure.
pub fn status(budget: &RunBudget, ledger: Option<Ledger>) -> BudgetStatus {
    let objective = budget.objective.clone();
    let Some(ledger) = ledger else {
        return BudgetStatus {
            objective,
            max_total_tokens: budget.max_total_tokens,
            max_cost_usd: budget.max_cost_usd,
            tokens: None,
            cost_usd: None,
            stranded: None,
            max_parallel: budget.max_parallel,
            open: None,
        };
    };
    // An objective's limits are its ledger's, raised since the run started or not.
    let (max_total_tokens, max_cost_usd, stranded, max_parallel, open) = match objective {
        Some(_) => (
            ledger.tokens.total,
            ledger.cost_usd.total,
            ledger.stranded,
            ledger.max_parallel,
            ledger.open,
        ),
        None => (
            budget.max_total_tokens,
            budget.max_cost_usd,
            None,
            None,
            None,
        ),
    };
    BudgetStatus {
        objective,
        max_total_tokens,
        max_cost_usd,
        tokens: Some(ledger.tokens),
        cost_usd: Some(ledger.cost_usd),
        stranded,
        max_parallel,
        open,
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
            ..RunBudget::default()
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
            ..RunBudget::default()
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
            max_cost_usd: Some(1.5),
            ..RunBudget::default()
        };
        assert!(
            error_text(&cost, None, "a", node)
                .starts_with("run budget exceeded: max_cost_usd 1.5; node 'a': generation")
        );
        // An objective's run names the ledger's limits now, raised since it started.
        let raised = objective_ledger(
            json!({"total": 1500, "used": 1490, "reserved": 0, "remaining": 10}),
            uncapped_cost(),
        );
        let frozen = objective("o", Some(1000), None);
        assert!(
            error_text(&frozen, Some(&raised), "a", node)
                .starts_with("run budget exceeded: max_total_tokens 1500 (used 1490); node 'a':"),
            "{}",
            error_text(&frozen, Some(&raised), "a", node)
        );
        assert!(
            error_text(&frozen, None, "a", node)
                .starts_with("run budget exceeded: max_total_tokens 1000; node 'a':")
        );
    }

    fn record(budget: Option<RunBudget>) -> WorkflowRunRecord {
        let mut record: WorkflowRunRecord = serde_json::from_value(json!({
            "run_id": "r1", "step": 0, "status": "running", "def_ref": "r1",
            "input": {}, "created_at": 0, "updated_at": 0
        }))
        .expect("record");
        record.budget = budget;
        record
    }

    fn objective(name: &str, tokens: Option<u64>, usd: Option<f64>) -> RunBudget {
        RunBudget {
            max_total_tokens: tokens,
            max_cost_usd: usd,
            objective: Some(name.into()),
            ..RunBudget::default()
        }
    }

    /// A `harness::budget::get` reply of an objective ledger.
    fn objective_ledger(tokens: Value, cost_usd: Value) -> Ledger {
        serde_json::from_value(
            json!({"id": "wfo:o", "tokens": tokens, "cost_usd": cost_usd,
                                      "stranded": {"tokens": 0, "cost_usd": 0.0}}),
        )
        .expect("ledger")
    }

    fn uncapped_cost() -> Value {
        json!({"total": null, "used": 0.0, "reserved": 0.0, "remaining": null})
    }

    #[test]
    fn an_objective_names_its_own_ledger_and_a_plain_run_keeps_wf_run_id() {
        assert_eq!(ledger_id(&record(Some(both()))), "wf:r1");
        assert_eq!(ledger_id(&record(None)), "wf:r1");
        assert_eq!(
            ledger_id(&record(Some(objective("mot-1.a:b_c", Some(5), None)))),
            "wfo:mot-1.a:b_c"
        );
    }

    /// A copy of the harness's `options.budget_ledger` (`BudgetLedger` in
    /// harness/src/types/turn.rs), which refuses any field it does not know.
    #[derive(Debug, PartialEq, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct HarnessBudgetLedger {
        id: String,
        #[serde(default)]
        max_total_tokens: Option<u64>,
        #[serde(default)]
        max_cost_usd: Option<f64>,
        #[serde(default)]
        max_parallel: Option<u32>,
    }

    #[test]
    fn the_budget_ledger_option_holds_only_what_the_harness_struct_knows() {
        let sent = |budget: RunBudget| {
            let mut payload = json!({"options": {"functions": {"allow": ["*"]}}});
            apply_to_send(&mut payload, &record(Some(budget)));
            let ledger: HarnessBudgetLedger =
                serde_json::from_value(payload["options"]["budget_ledger"].clone())
                    .unwrap_or_else(|e| panic!("the harness would refuse it: {e}: {payload}"));
            (ledger, payload["options"]["functions"]["deny"].clone())
        };
        let (ledger, deny) = sent(RunBudget {
            max_parallel: Some(2),
            ..objective("o", Some(1000), Some(0.5))
        });
        assert_eq!(
            ledger,
            HarnessBudgetLedger {
                id: "wfo:o".into(),
                max_total_tokens: Some(1000),
                max_cost_usd: Some(0.5),
                max_parallel: Some(2),
            }
        );
        // No node of a capped run may raise a limit a person set.
        assert_eq!(
            deny,
            json!([
                "workflow::start",
                "harness::send",
                "workflow::objective::raise"
            ])
        );
        let (ledger, _) = sent(RunBudget {
            max_cost_usd: Some(1.5),
            ..RunBudget::default()
        });
        assert_eq!(
            ledger,
            HarnessBudgetLedger {
                id: "wf:r1".into(),
                max_total_tokens: None,
                max_cost_usd: Some(1.5),
                max_parallel: None,
            }
        );
    }

    #[test]
    fn a_start_with_other_limits_than_the_objectives_is_refused() {
        // $2.01 is stored floored, as 2009999 micro-dollars.
        let ledger = objective_ledger(
            json!({"total": 1000, "used": 600, "reserved": 0, "remaining": 400}),
            json!({"total": 2.009999, "used": 0.42, "reserved": 0.0, "remaining": 1.589999}),
        );
        let want = "objective `o` has a budget of max_total_tokens 1000 and max_cost_usd \
                    2.009999, 600 tokens and $0.42 used; a start cannot change it: omit the \
                    limits, or raise it with workflow::objective::raise";
        for (tokens, usd) in [
            (Some(2000), None),
            (None, Some(2.02)),
            (Some(1000), Some(2.0)),
        ] {
            let mut budget = objective("o", tokens, usd);
            assert_eq!(
                join(&mut budget, Some(&ledger)),
                Err(want.to_string()),
                "{tokens:?} {usd:?}"
            );
        }
        // A dimension the objective was created without is another limit too.
        let tokens_only = objective_ledger(
            json!({"total": 1000, "used": 0, "reserved": 0, "remaining": 1000}),
            uncapped_cost(),
        );
        let err = join(&mut objective("o", None, Some(1.0)), Some(&tokens_only)).unwrap_err();
        assert!(
            err.starts_with("objective `o` has a budget of max_total_tokens 1000, 0 tokens used;"),
            "{err}"
        );
        // The same limits, cost compared in floored micro-dollars, pass.
        let mut same = objective("o", Some(1000), Some(2.01));
        assert_eq!(join(&mut same, Some(&ledger)), Ok(()));
        assert_eq!(same, objective("o", Some(1000), Some(2.01)));
    }

    #[test]
    fn a_start_without_limits_takes_the_objectives() {
        // $4.18 is stored floored, as 4179999 micro-dollars, and reported as 4.179999.
        let ledger = objective_ledger(
            json!({"total": 1000, "used": 600, "reserved": 0, "remaining": 400}),
            json!({"total": 4.179999, "used": 0.42, "reserved": 0.0, "remaining": 3.759999}),
        );
        let mut budget = objective("o", None, None);
        assert_eq!(join(&mut budget, Some(&ledger)), Ok(()));
        assert_eq!(budget.max_total_tokens, Some(1000));
        // The reported float floors one micro-dollar below what is stored, which
        // the harness would refuse as other limits; what the run sends floors back.
        assert_eq!(floored_microusd(4.179999), 4_179_998);
        let usd = budget.max_cost_usd.expect("the cost limit");
        assert_eq!(floored_microusd(usd), 4_179_999);
        assert!((usd - 4.179999).abs() < 1e-6, "{usd}");
        // An uncapped dimension stays uncapped.
        let tokens_only = objective_ledger(
            json!({"total": 1000, "used": 0, "reserved": 0, "remaining": 1000}),
            uncapped_cost(),
        );
        let mut budget = objective("o", None, None);
        assert_eq!(join(&mut budget, Some(&tokens_only)), Ok(()));
        assert_eq!(budget, objective("o", Some(1000), None));
    }

    #[test]
    fn the_first_start_of_an_objective_needs_a_limit() {
        assert_eq!(
            join(&mut objective("o", None, None), None),
            Err(
                "objective `o` has no budget yet: its first run needs max_total_tokens, \
                 max_cost_usd or max_parallel"
                    .to_string()
            )
        );
        let mut first = objective("o", Some(1000), None);
        assert_eq!(join(&mut first, None), Ok(()));
        assert_eq!(first, objective("o", Some(1000), None));
        // max_parallel alone is a limit.
        let parallel = RunBudget {
            max_parallel: Some(2),
            ..objective("o", None, None)
        };
        let mut first = parallel.clone();
        assert_eq!(join(&mut first, None), Ok(()));
        assert_eq!(first, parallel);
    }

    #[test]
    fn a_spent_objective_refuses_the_start_with_its_numbers() {
        let spent = objective_ledger(
            json!({"total": 1000, "used": 1000, "reserved": 0, "remaining": 0}),
            uncapped_cost(),
        );
        assert_eq!(
            join(&mut objective("o", None, None), Some(&spent)),
            Err("objective `o` is spent: 1000 of 1000 tokens used".to_string())
        );
        // Room held by generations in flight is not left either.
        let held = objective_ledger(
            json!({"total": 1000, "used": 600, "reserved": 400, "remaining": 0}),
            uncapped_cost(),
        );
        assert_eq!(
            join(&mut objective("o", Some(1000), None), Some(&held)),
            Err("objective `o` is spent: 600 of 1000 tokens used, 400 reserved".to_string())
        );
        let cost = objective_ledger(
            json!({"total": null, "used": 10, "reserved": 0, "remaining": null}),
            json!({"total": 0.5, "used": 0.5, "reserved": 0.0, "remaining": 0.0}),
        );
        assert_eq!(
            join(&mut objective("o", None, None), Some(&cost)),
            Err("objective `o` is spent: $0.5 of $0.5 used".to_string())
        );
    }

    #[test]
    fn an_objectives_status_shows_its_ledgers_limits_and_what_a_restart_charged() {
        let mut reply = reply();
        reply["stranded"] = json!({"tokens": 150, "cost_usd": 0.06});
        let ledger: Ledger = serde_json::from_value(reply).expect("ledger");
        // A raise after the run started: the ledger's limits, not the run's.
        let mut raised = ledger.clone();
        raised.tokens.total = Some(300000);
        assert_eq!(
            json!(status(
                &objective("o", Some(200000), Some(1.5)),
                Some(raised)
            )),
            json!({"objective": "o", "max_total_tokens": 300000, "max_cost_usd": 1.5,
                   "tokens": {"total": 300000, "used": 187344, "reserved": 0, "remaining": 12656},
                   "cost_usd": {"total": 1.5, "used": 0.92, "reserved": 0.0, "remaining": 0.58},
                   "stranded": {"tokens": 150, "cost_usd": 0.06}})
        );
        // A plain run's status keeps today's JSON, whatever the harness adds.
        assert_eq!(
            json!(status(&both(), Some(ledger))),
            json!({"max_total_tokens": 200000, "max_cost_usd": 1.5,
                   "tokens": {"total": 200000, "used": 187344, "reserved": 0, "remaining": 12656},
                   "cost_usd": {"total": 1.5, "used": 0.92, "reserved": 0.0, "remaining": 0.58}})
        );
    }

    #[test]
    fn an_objective_name_is_1_to_100_of_letters_digits_and_dot_underscore_colon_dash() {
        for good in ["a", "MOT-6188", "kit.0_2:6-x", &"x".repeat(100)] {
            assert_eq!(check_objective(good), Ok(()), "{good}");
        }
        for bad in ["", "a b", "a/b", "ação", "a*", &"x".repeat(101)] {
            let err = check_objective(bad).unwrap_err();
            assert!(
                err.starts_with("`objective` must be 1 to 100 characters of"),
                "{bad}: {err}"
            );
        }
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
