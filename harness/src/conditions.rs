//! Fire-time gating: the typed contract for the conditions a binding declares
//! (architecture/observer-bindings.md § The condition contract).
//!
//! One rule shapes this module: a declared condition that ERRORS skips the
//! delivery and says why. The engine's own condition contract treats an
//! erroring condition as "proceed is false" silently, so one typo'd function
//! id starves a binding forever with no signal anywhere; here the reason
//! lands on the delivery record.
//!
//! There are no built-in reaction gates anymore — they existed to bound
//! event-spawned agent chains, and a binding no longer starts an agent.
//! Nothing throttles a notify or call binding besides its own `lifecycle` and
//! conditions.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bindings::Binding;
use crate::deps::Deps;
use crate::policy::CompiledPolicy;
use crate::types::turn::FunctionPolicy;

/// Why a fire did not deliver. Carried onto the delivery record so "it never
/// fired" is always answerable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skip {
    pub gate: &'static str,
    pub reason: String,
    /// Whether this blocked fire also retires the binding (a spent
    /// lifecycle); a plain condition skip leaves it active.
    pub retire: bool,
    /// How far the condition says it is.
    pub progress: Option<Progress>,
}

/// How far a condition is that waits for several things: 7 of 10 arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Progress {
    pub have: u64,
    pub of: u64,
}

impl Skip {
    fn new(gate: &'static str, reason: impl Into<String>, retire: bool) -> Self {
        Self {
            gate,
            reason: reason.into(),
            retire,
            progress: None,
        }
    }

    /// A skip that means the binding CANNOT deliver as configured — the
    /// condition call itself failed (errored, policy-blocked, or
    /// approval-blocked), as opposed to a healthy condition answering "not
    /// yet". These starve every future fire the same way, so the owner gets a
    /// notification (once per binding), not just the transcript record a
    /// parked session never reads.
    pub fn is_condition_failure(&self) -> bool {
        matches!(
            self.gate,
            "condition-error" | "condition-policy" | "condition-approval"
        )
    }
}

/// What a condition function returns.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case", tag = "decision")]
pub enum Decision {
    /// Deliver. A returned `payload` REPLACES the event for the remaining
    /// conditions and for the dispatched call — this is how a barrier hands
    /// its accumulated results downstream.
    Allow {
        #[serde(default)]
        payload: Option<Value>,
    },
    /// Do not deliver. A recurring binding stays active.
    Skip {
        #[serde(default)]
        reason: Option<String>,
        /// A [`Progress`]; anything else is ignored.
        #[serde(default)]
        progress: Value,
    },
}

/// Parse a condition's answer. An unparseable answer is a `skip` with the
/// reason attached rather than a silent pass: a condition that cannot say
/// what it decided has not decided anything.
pub fn parse_decision(raw: &Value) -> Result<Decision, String> {
    // A bare boolean is accepted as sugar — plenty of predicates already
    // answer `true`/`false`, and rejecting them would push authors into
    // wrapper functions for no gain.
    if let Some(b) = raw.as_bool() {
        return Ok(if b {
            Decision::Allow { payload: None }
        } else {
            Decision::Skip {
                reason: Some("condition returned false".into()),
                progress: Value::Null,
            }
        });
    }
    serde_json::from_value(raw.clone()).map_err(|e| format!("undecipherable condition result: {e}"))
}

/// Run every declared condition in order, short-circuiting on the first skip.
/// Returns the (possibly condition-substituted) event to deliver.
pub async fn evaluate(deps: &Deps, binding: &Binding, event: Value) -> Result<Value, Skip> {
    let mut event = event;
    let policy = CompiledPolicy::from(binding.capability.as_ref());
    let now = match binding.conditions.is_empty() {
        true => None,
        // Boxed: a delivery's future is deep already.
        false => Box::pin(crate::limits::by_now(deps, binding))
            .await
            .map_err(|e| Skip::new("condition-policy", e, false))?,
    };
    for condition in &binding.conditions {
        let allowed = condition_allowed(&policy, &condition.function_id).and_then(|()| {
            crate::limits::still_runs(now.as_ref(), &condition.function_id, &Value::Null)
        });
        if let Err(e) = allowed {
            return Err(Skip::new(
                "condition-policy",
                format!("`{}`: {e}", condition.function_id),
                false,
            ));
        }
        let payload = json!({
            "event": event,
            "condition_config": condition.config.clone().unwrap_or(Value::Null),
            "binding": { "id": binding.id, "fires": binding.fires },
            "context": { "owner_session_id": binding.owner.session_id },
        });
        if let Err(e) = crate::functions::observe::approval_allows_unattended(
            deps,
            &condition.function_id,
            &binding.owner.session_id,
            &payload,
            now.as_ref().is_some_and(FunctionPolicy::asks),
        )
        .await
        {
            return Err(Skip::new(
                "condition-approval",
                format!("`{}`: {e}", condition.function_id),
                false,
            ));
        }
        let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
        let request: iii_sdk::protocol::CallRequestWithMetadata = iii_sdk::protocol::CallRequest {
            function_id: condition.function_id.clone(),
            payload,
            action: None,
            timeout_ms: Some(timeout_ms),
        }
        .into();
        let stamp = crate::clients::engine::check_stamp(&binding.owner.session_id);
        let raw = deps.iii.call(request.metadata(stamp)).await;

        let decision = match raw {
            Ok(v) => parse_decision(&v),
            // An erroring condition is a SKIP with the error attached — never a
            // silent pass (which would run an ungated reaction) and never a
            // silent stall (the engine's behaviour).
            Err(e) => Err(format!("condition call failed: {e}")),
        };

        match decision {
            Ok(Decision::Allow { payload: None }) => {}
            Ok(Decision::Allow {
                payload: Some(next),
            }) => event = next,
            Ok(Decision::Skip { reason, progress }) => {
                let skip = Skip::new(
                    "condition",
                    format!(
                        "`{}` skipped this fire: {}",
                        condition.function_id,
                        reason.unwrap_or_else(|| "no reason given".into())
                    ),
                    false,
                );
                return Err(Skip {
                    progress: serde_json::from_value(progress).ok(),
                    ..skip
                });
            }
            Err(e) => {
                return Err(Skip::new(
                    "condition-error",
                    format!("`{}`: {e}", condition.function_id),
                    false,
                ));
            }
        }
    }
    Ok(event)
}

fn condition_allowed(policy: &CompiledPolicy, target: &str) -> Result<(), String> {
    if target.is_empty() {
        return Err("condition function id is empty".into());
    }
    if target.starts_with("harness::") {
        return Err("internal harness functions cannot be conditions".into());
    }
    if !policy.allows(target) {
        return Err("outside the policy this binding was registered with".into());
    }
    crate::limits::persons_only(target, &Value::Null).map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decisions_parse_from_the_typed_shape_and_bare_booleans() {
        assert!(matches!(
            parse_decision(&json!({ "decision": "allow" })).unwrap(),
            Decision::Allow { payload: None }
        ));
        assert!(matches!(
            parse_decision(&json!({ "decision": "allow", "payload": { "n": 1 } })).unwrap(),
            Decision::Allow { payload: Some(_) }
        ));
        assert!(matches!(
            parse_decision(&json!({ "decision": "skip", "reason": "not yet" })).unwrap(),
            Decision::Skip { .. }
        ));
        assert!(matches!(
            parse_decision(&json!(true)).unwrap(),
            Decision::Allow { .. }
        ));
        assert!(matches!(
            parse_decision(&json!(false)).unwrap(),
            Decision::Skip { .. }
        ));
    }

    /// Prevents: a condition of another worker that says its progress in its
    /// own way counting as broken, which tells the owner about a failure.
    #[test]
    fn a_skip_says_how_far_it_is() {
        let progress = |answer: Value| match parse_decision(&answer).unwrap() {
            Decision::Skip { progress, .. } => serde_json::from_value::<Progress>(progress).ok(),
            Decision::Allow { .. } => panic!("a skip"),
        };
        let skip = |progress: Value| json!({ "decision": "skip", "progress": progress });
        let seven = Some(Progress { have: 7, of: 10 });
        assert_eq!(progress(skip(json!({ "have": 7, "of": 10 }))), seven);
        assert_eq!(progress(skip(json!("70 %"))), None);
        assert_eq!(progress(json!({ "decision": "skip" })), None);
        assert_eq!(progress(json!(false)), None);
    }

    #[test]
    fn an_undecipherable_answer_is_an_error_not_a_pass() {
        // The engine's contract passes anything that is not literally `false`;
        // ours refuses to guess, and the caller turns this into a recorded skip.
        assert!(parse_decision(&json!({ "ok": true })).is_err());
        assert!(parse_decision(&json!("yes")).is_err());
        assert!(parse_decision(&json!(null)).is_err());
    }

    #[test]
    fn only_condition_failures_warrant_an_owner_notice() {
        // "Not yet" is the barrier's normal answer N-1 times — it must stay
        // silent. A condition that cannot even be evaluated starves the
        // binding forever and must not.
        let failure = |gate| Skip::new(gate, "r", false).is_condition_failure();
        assert!(failure("condition-error"));
        assert!(failure("condition-policy"));
        assert!(failure("condition-approval"));
        assert!(!failure("condition"));
        assert!(!failure("lifecycle"));
    }

    #[test]
    fn stored_conditions_stay_inside_the_frozen_capability() {
        let policy = CompiledPolicy::from(Some(&FunctionPolicy {
            allow: vec!["state::*".into(), "harness::*".into()],
            deny: vec!["state::delete".into()],
            expose: Default::default(),
            ..Default::default()
        }));

        assert!(condition_allowed(&policy, "state::get").is_ok());
        assert!(condition_allowed(&policy, "").is_err());
        assert!(condition_allowed(&policy, "state::delete").is_err());
        assert!(condition_allowed(&policy, "shell::run").is_err());
        assert!(condition_allowed(&policy, "harness::state::set").is_err());
    }

    /// Also one that was stored before it was refused when it is made.
    #[test]
    fn a_stored_condition_changes_no_chat() {
        let policy = CompiledPolicy::from(Some(&FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        }));
        let reason = condition_allowed(&policy, "session::create").unwrap_err();
        assert!(reason.contains("only a person"), "{reason}");
        assert_eq!(condition_allowed(&policy, "session::get"), Ok(()));
    }
}
