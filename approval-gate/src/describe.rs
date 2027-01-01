//! What a held call would do, in its worker's words, for the person who
//! decides about it.
//!
//! A function names its describer in its metadata (`approval_describe`). When
//! the gate holds a call it asks that function, before anybody said yes and
//! with the call's arguments, but for its credentials: the answer goes on the
//! pending record, and into its events. It asks only what may see them and
//! changes nothing: another function of the very connection that serves the
//! called one, marked `read_only`, that no list, deny rule or mark this gate
//! knows covers. Where a policy function decides what no rule does, it decides
//! about this one too, and first of all when `always_judge` lists it. The harness's rules and other pre-call hooks are not
//! asked about it. No sentence is never a reason to deny.

use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, CallRequestWithMetadata, IIIClient};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::config::WorkerConfig;
use crate::credentials::{self, Contract};
use crate::policy::{self, NEEDS_HUMAN, PolicyVerdict, detached, error_kind};

/// The metadata key that names a function's describer.
pub const APPROVAL_DESCRIBE: &str = "approval_describe";

/// The longest a hold waits for the sentence, the lookups before it included.
pub const DESCRIBE_BUDGET: Duration = Duration::from_secs(2);
/// What `within_ms` leaves for the answer's way back.
const WAY_BACK: Duration = Duration::from_millis(100);

/// Why a lookup found nothing.
const UNKNOWN: &str = "not found";

/// The held call.
#[derive(Debug, Clone, Copy)]
pub struct Held<'a> {
    pub session_id: &'a str,
    pub function_id: &'a str,
    /// Where it runs.
    pub namespace: Option<&'a str>,
    pub arguments: &'a Value,
}

/// What the call's worker says it would do, as it wrote it. `None` when the
/// function names no describer, the gate may not ask it, or no text came
/// `within` the time.
pub async fn sentence(
    client: &IIIClient,
    cfg: &WorkerConfig,
    held: Held<'_>,
    within: Duration,
) -> Option<String> {
    match ask(client, cfg, held, Instant::now() + within).await {
        Ok(sentence) => sentence,
        Err(why) => {
            tracing::warn!(function_id = %held.function_id, %why, "the held call has no sentence of its worker");
            None
        }
    }
}

async fn ask(
    client: &IIIClient,
    cfg: &WorkerConfig,
    held: Held<'_>,
    deadline: Instant,
) -> Result<Option<String>, String> {
    let mut called = json!({ "function_id": held.function_id });
    if let Some(namespace) = held.namespace {
        called["namespace"] = json!(namespace);
    }
    let called = match call(client, "engine::functions::info", None, called, deadline).await {
        // The call fails by itself.
        Err(why) if why == UNKNOWN => return Ok(None),
        called => called?,
    };
    let Some(describer) = called["metadata"][APPROVAL_DESCRIBE].as_str() else {
        return Ok(None);
    };
    let (Some(worker), Some(namespace)) =
        (called["worker_name"].as_str(), called["namespace"].as_str())
    else {
        return Err("the engine does not say whose function it is".into());
    };
    // What the connection that serves the call registered decides.
    let theirs = json!({ "name": worker, "namespace": namespace });
    let theirs = call(client, "engine::workers::info", None, theirs, deadline).await?;
    may_be_asked(&theirs, held.function_id, describer)?;
    // The called function's own contract says what else is a credential.
    let contract = Contract::Read(policy::format_of(&called));
    let (arguments, withheld) = credentials::for_policy(held.arguments, &contract);
    let mut question = json!({ "arguments": arguments, "within_ms": within_ms(deadline) });
    // The operator's own choice, so no warning.
    if crate::ladder::is_blocked(cfg, Some(namespace), describer, &question) {
        tracing::debug!(%describer, "denied or held on this deployment, so it is not asked");
        return Ok(None);
    }
    if withheld.is_everything() && credentials::holds_values(held.arguments) {
        return Err("its contract can't be followed, so any argument may be a credential".into());
    }
    let ruled = crate::ladder::is_allowed_by_rule(cfg, Some(namespace), describer, &question);
    let judged = cfg
        .always_judge_patterns()?
        .matching(Some(namespace), None, describer)
        .is_some();
    if judged && cfg.policy.is_none() {
        return Ok(None);
    }
    let checks = [
        cfg.policy.as_ref().filter(|_| judged),
        cfg.policy_for_the_rest().filter(|_| !ruled),
    ];
    for (judged, policy) in [true, false].into_iter().zip(checks) {
        let Some(policy) = policy else { continue };
        let left = u64::try_from(left(deadline).as_millis()).unwrap_or(u64::MAX);
        let mut policy = policy.clone();
        policy.timeout_ms = policy.timeout_ms.min(left);
        let subject = policy::Subject {
            function_id: describer,
            namespace: Some(namespace),
            implicit_namespace: None,
            session_id: held.session_id,
            args: &question,
            judged,
        };
        match policy::consult(client, &policy, &subject).await {
            PolicyVerdict::Allow => {}
            PolicyVerdict::Deny { .. } | PolicyVerdict::NeedsApproval { .. } => {
                tracing::debug!(%describer, "the policy does not allow it, so it is not asked");
                return Ok(None);
            }
            PolicyVerdict::Unparseable { error } | PolicyVerdict::Unavailable { error } => {
                return Err(format!(
                    "the policy did not decide about {describer}: {error}"
                ));
            }
        }
        question["within_ms"] = json!(within_ms(deadline));
    }
    if question["within_ms"] == 0 {
        return Err("out of time".into());
    }
    let answer = call(client, describer, Some(namespace), question, deadline).await?;
    match answer["summary"].as_str() {
        Some(summary) => Ok(Some(summary.to_string())),
        None => Err(format!("{describer} answered without a `summary`")),
    }
}

/// Whether `describer` is one to ask about a call of `function_id`. `worker` is
/// the engine's answer about the called function's connection.
fn may_be_asked(worker: &Value, function_id: &str, describer: &str) -> Result<(), String> {
    let registered = |id: &str| {
        let functions = worker["functions"].as_array()?;
        functions
            .iter()
            .find(|function| function["function_id"] == id)
    };
    let refused = |why: &str| Err(format!("{describer} {why}"));
    if describer == function_id {
        return refused("is the held function itself");
    }
    let (Some(_), Some(row)) = (registered(function_id), registered(describer)) else {
        return refused("is not a function of the same worker");
    };
    if row["metadata"]["read_only"] != true {
        return refused("is not marked `read_only`");
    }
    if !matches!(
        row["metadata"][NEEDS_HUMAN],
        Value::Null | Value::Bool(false)
    ) {
        return refused("needs a person itself");
    }
    Ok(())
}

/// How long an answer still counts, for the one who gives it.
fn within_ms(deadline: Instant) -> u64 {
    let within = left(deadline).saturating_sub(WAY_BACK).as_millis();
    u64::try_from(within).unwrap_or(u64::MAX)
}

fn left(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

/// One call that ends at `deadline`, and is not made after it.
async fn call(
    client: &IIIClient,
    function_id: &str,
    namespace: Option<&str>,
    payload: Value,
    deadline: Instant,
) -> Result<Value, String> {
    let timeout_ms = u64::try_from(left(deadline).as_millis()).unwrap_or(u64::MAX);
    if timeout_ms == 0 {
        return Err("out of time".into());
    }
    let mut request = CallRequestWithMetadata::from(CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    });
    if let Some(namespace) = namespace {
        request = request.namespace(namespace);
    }
    let client = client.clone();
    let asked = detached(async move {
        client.call(request).await.map_err(|error| match error {
            Error::Remote { code, .. } if code.eq_ignore_ascii_case("not_found") => UNKNOWN.into(),
            error => error_kind(&error),
        })
    });
    tokio::time::timeout_at(deadline, asked)
        .await
        .map_err(|_elapsed| "no answer in time".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worker(functions: Value) -> Value {
        json!({ "worker": { "name": "pay" }, "functions": functions })
    }

    fn row(id: &str, metadata: Value) -> Value {
        json!({ "function_id": id, "namespace": "laptop", "metadata": metadata })
    }

    /// Prevents: the gate running something nobody said yes to, or showing the
    /// call's arguments to a worker they are not for.
    #[test]
    fn only_a_reading_function_of_the_same_worker_is_asked() {
        let send = || row("pay::send", json!({ APPROVAL_DESCRIBE: "pay::describe" }));
        let reads = || row("pay::describe", json!({ "read_only": true }));
        let ask = |functions: Value, describer: &str| {
            may_be_asked(&worker(functions), "pay::send", describer)
        };
        ask(json!([send(), reads()]), "pay::describe").unwrap();
        for (functions, describer, why) in [
            (json!([send(), reads()]), "pay::send", "itself"),
            (json!([send()]), "pay::describe", "same worker"),
            (json!([reads()]), "pay::describe", "same worker"),
            (Value::Null, "pay::describe", "same worker"),
            (
                json!([send(), row("pay::describe", json!({}))]),
                "pay::describe",
                "read_only",
            ),
            (
                json!([send(), row("pay::describe", json!({ "read_only": "true" }))]),
                "pay::describe",
                "read_only",
            ),
            (
                json!([
                    send(),
                    row(
                        "pay::describe",
                        json!({ "read_only": true, "needs_human": true })
                    )
                ]),
                "pay::describe",
                "needs a person",
            ),
        ] {
            let refused = ask(functions, describer).unwrap_err();
            assert!(refused.contains(why), "{refused}");
        }
    }

    /// Prevents: the gate running what the operator closed, for itself.
    #[test]
    fn what_the_deployment_denies_or_holds_is_not_asked() {
        let question = json!({ "arguments": { "to": "a" }, "within_ms": 1 });
        let is_blocked = |cfg: &WorkerConfig| {
            crate::ladder::is_blocked(cfg, Some("laptop"), "pay::describe", &question)
        };
        assert!(!is_blocked(&WorkerConfig::default()));
        for blocked in [
            WorkerConfig {
                never: vec!["pay::desc*".into()],
                ..WorkerConfig::default()
            },
            WorkerConfig {
                always_ask: vec!["pay::describe".into()],
                ..WorkerConfig::default()
            },
            WorkerConfig {
                rules: vec![json!("!pay::describe")],
                ..WorkerConfig::default()
            },
            WorkerConfig {
                rules: vec![json!({ "function": "pay::*", "action": "deny", "modes": ["full"] })],
                ..WorkerConfig::default()
            },
            // One line can't be read (`mode`): it may have been a deny.
            WorkerConfig {
                rules: vec![json!({ "function": "x::y", "action": "deny", "mode": ["full"] })],
                ..WorkerConfig::default()
            },
            // The namespace as it was written before there were namespaces.
            WorkerConfig {
                never: vec!["laptop::pay::*".into()],
                ..WorkerConfig::default()
            },
            WorkerConfig {
                rules: vec![json!("!laptop::pay::describe")],
                ..WorkerConfig::default()
            },
        ] {
            assert!(is_blocked(&blocked), "{blocked:?}");
        }
    }
}
