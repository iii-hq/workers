//! Admission control for sub-agents (ARCHITECTURE §6.4, contracts C5, C9).
//!
//! Before `harness::spawn` creates a sub-agent it asks the control plane
//! (class `agent`). `granted` and `unavailable` go on; `queued`, `denied` and
//! `requires_approval` refuse the spawn with the reason, because a spawn has
//! no queue and the agent knows to try again. The decision is recorded in the
//! child's metadata under [`METADATA_KEY`], which the record shows as the
//! `admission` and `lease_id` attributes, and the lease goes back when the
//! child's turn ends.

use std::sync::Arc;

use iii_activity::{
    AdmissionActivity, AdmissionDecision, AdmissionRequest, Decision,
    admission::{release, request},
};
use iii_sdk::IIIClient;
use serde_json::{Map, Value, json};

use super::context::{KIND, PROVIDER};
use crate::deps::Deps;
use crate::error::HarnessError;

/// Session metadata key of the decision a sub-agent started under.
pub const METADATA_KEY: &str = "activity_admission";

/// The lease a session's metadata records, when it has one.
pub fn lease_of(metadata: &Map<String, Value>) -> Option<String> {
    metadata
        .get(METADATA_KEY)?
        .get("lease_id")?
        .as_str()
        .map(str::to_owned)
}

/// The admission a spawn went on under.
pub struct Admitted {
    /// What to store in the child's metadata under [`METADATA_KEY`].
    pub record: Value,
    guard: LeaseGuard,
}

impl Admitted {
    /// The spawn succeeded: the lease now belongs to the child, released
    /// when its turn ends.
    pub fn keep(mut self) {
        self.guard.lease = None;
    }
}

/// Releases a lease that was never given to a child (the spawn failed after
/// it was granted).
struct LeaseGuard {
    iii: Arc<IIIClient>,
    lease: Option<String>,
}

impl Drop for LeaseGuard {
    fn drop(&mut self) {
        let Some(lease) = self.lease.take() else {
            return;
        };
        let iii = self.iii.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { release(&iii, &lease).await });
        }
    }
}

/// Asks before a sub-agent is created. `session_id` names the child when the
/// spawn does; otherwise the request names the spawn itself.
pub async fn admit_spawn(deps: &Deps, session_id: Option<&str>) -> Result<Admitted, HarnessError> {
    let external_id = session_id
        .map(str::to_owned)
        .unwrap_or_else(|| format!("spawn-{}", uuid::Uuid::new_v4()));
    let decision = request(
        &deps.iii,
        AdmissionRequest::new(AdmissionActivity {
            provider: PROVIDER.into(),
            kind: KIND.into(),
            external_id,
            command_name: None,
            subcommand: None,
        }),
    )
    .await;
    decide(deps.iii.clone(), decision)
}

fn decide(iii: Arc<IIIClient>, decision: AdmissionDecision) -> Result<Admitted, HarnessError> {
    match decision.decision {
        Decision::Granted => Ok(Admitted {
            record: json!({ "decision": "granted", "lease_id": decision.lease_id }),
            guard: LeaseGuard {
                iii,
                lease: decision.lease_id,
            },
        }),
        Decision::Unavailable => Ok(Admitted {
            record: json!({ "decision": "unavailable" }),
            guard: LeaseGuard { iii, lease: None },
        }),
        _ => {
            // A held spawn is not queued: give back the place the control
            // plane kept for it.
            if let Some(lease) = decision.lease_id.clone() {
                let iii = iii.clone();
                if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                    runtime.spawn(async move { release(&iii, &lease).await });
                }
            }
            Err(refusal(&decision))
        }
    }
}

/// Why a spawn is refused, for the agent: what holds it, and that it may try
/// again. No time estimate.
pub fn refusal(decision: &AdmissionDecision) -> HarnessError {
    let why = match decision.reason.as_deref() {
        Some("project_limit") => "the project is at its agent limit".to_owned(),
        Some("class_limit") => "the machine is at its agent limit".to_owned(),
        Some("memory_reserve" | "project_memory") => "the machine is low on memory".to_owned(),
        Some("daily_cost") => "the project reached its daily cost limit".to_owned(),
        Some("machine_daily_cost") => "the machine reached its daily cost limit".to_owned(),
        Some(other) => format!("admission control holds it ({other})"),
        None => "admission control holds it".to_owned(),
    };
    let (code, message) = match decision.decision {
        Decision::RequiresApproval => (
            "admission_requires_approval",
            format!(
                "sub-agent not started: {why}, and it needs the person's approval, which waits in \
                 Activity. Try again once it is approved."
            ),
        ),
        Decision::Denied => ("admission_denied", format!("sub-agent not started: {why}.")),
        _ => (
            "admission_queued",
            format!("sub-agent not started: {why}. Try again when a running agent finishes."),
        ),
    };
    HarnessError::rejected(
        code,
        message,
        json!({ "reason": decision.reason, "attention_id": decision.attention_id }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decision(decision: Decision, reason: Option<&str>) -> AdmissionDecision {
        AdmissionDecision {
            decision,
            lease_id: None,
            position: Some(2),
            reason: reason.map(str::to_owned),
            attention_id: None,
        }
    }

    fn message(error: HarnessError) -> String {
        let HarnessError::Rejected(wire) = error else {
            panic!("a rejection")
        };
        let body: Value = serde_json::from_str(&wire).unwrap();
        body["message"].as_str().unwrap().to_owned()
    }

    #[test]
    fn a_queued_spawn_says_what_holds_it_and_promises_no_time() {
        let said = message(refusal(&decision(Decision::Queued, Some("project_limit"))));
        assert!(said.contains("the project is at its agent limit"), "{said}");
        assert!(said.contains("Try again"), "{said}");
        assert!(
            !said.contains("second") && !said.contains("minute"),
            "{said}"
        );
        assert!(
            message(refusal(&decision(Decision::Queued, Some("class_limit"))))
                .contains("the machine is at its agent limit")
        );
    }

    #[test]
    fn denied_and_requires_approval_have_their_own_codes() {
        let denied = refusal(&decision(Decision::Denied, Some("budget")));
        assert_eq!(denied.rejected_code().as_deref(), Some("admission_denied"));
        let approval = refusal(&decision(Decision::RequiresApproval, Some("daily_cost")));
        assert_eq!(
            approval.rejected_code().as_deref(),
            Some("admission_requires_approval")
        );
        assert!(message(approval).contains("approval"));
        let machine = refusal(&decision(
            Decision::RequiresApproval,
            Some("machine_daily_cost"),
        ));
        assert!(message(machine).contains("the machine reached its daily cost limit"));
    }

    fn offline() -> Arc<IIIClient> {
        Arc::new(iii_sdk::register_worker(
            "ws://127.0.0.1:1",
            iii_sdk::InitOptions::default(),
        ))
    }

    #[tokio::test]
    async fn no_answer_goes_on_and_is_recorded_as_unavailable() {
        let admitted = decide(offline(), AdmissionDecision::unavailable()).unwrap();
        assert_eq!(admitted.record, json!({ "decision": "unavailable" }));
        admitted.keep();
    }

    #[tokio::test]
    async fn a_grant_goes_on_with_its_lease_and_a_held_spawn_is_refused() {
        let mut granted = decision(Decision::Granted, None);
        granted.lease_id = Some("l_7".into());
        let admitted = decide(offline(), granted).unwrap();
        assert_eq!(admitted.record["lease_id"], "l_7");
        admitted.keep();
        for held in [
            Decision::Queued,
            Decision::Denied,
            Decision::RequiresApproval,
        ] {
            assert!(decide(offline(), decision(held, Some("class_limit"))).is_err());
        }
    }

    #[test]
    fn the_lease_is_read_from_the_recorded_decision() {
        let metadata = json!({ METADATA_KEY: { "decision": "granted", "lease_id": "l_1" } });
        assert_eq!(
            lease_of(metadata.as_object().unwrap()).as_deref(),
            Some("l_1")
        );
        let none = json!({ METADATA_KEY: { "decision": "unavailable" } });
        assert_eq!(lease_of(none.as_object().unwrap()), None);
    }
}
