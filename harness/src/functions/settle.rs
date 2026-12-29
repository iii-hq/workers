//! `harness::settle` — an agent says that its own conversation is done.
//!
//! `session::settle` takes any conversation and stays with the person. This
//! one is always about the conversation that calls it: the turn loop stamps
//! the id, and a rule of the conversation (`harness::observe` with this as its
//! target) settles the one it belongs to, whatever its event says.
//!
//! While something in it waits for the person it says no. A rule that fires
//! then has had its event: it does not settle later by itself.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;

pub const ID: &str = "harness::settle";

pub const DESC: &str = "Say that this conversation is done: it moves under Settled in the person's \
     list, nothing of it is touched, and the next message opens it again. Only when the person \
     asked for it, as your last call. For \"once X happens, settle\", make it the `target` of a \
     harness::observe with `once: true`: no turn starts for it. `settled: false` takes it \
     back. Only the main conversation, never a sub-agent's or a side chat's.";

/// What a call answers while something waits.
pub const WAITS: &str = "Something in this conversation waits for the person, so it stays open";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SettleRequest {
    /// Stamped by the harness for an agent's call; whoever calls from outside
    /// a turn names the conversation.
    #[serde(default)]
    pub session_id: String,
    /// `false` opens it again.
    #[serde(default = "yes")]
    pub settled: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SettleResponse {
    pub settled: bool,
    /// Why it is not what was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

pub async fn handle(deps: &Deps, req: SettleRequest) -> Result<SettleResponse, HarnessError> {
    run(deps, &req.session_id, req.settled, "agent").await
}

/// `by`: for whoever reads `metadata.settled.by` later.
async fn run(
    deps: &Deps,
    session_id: &str,
    settled: bool,
    by: &str,
) -> Result<SettleResponse, HarnessError> {
    let session = deps.session().await;
    if !settled {
        session.reopen(session_id).await?;
    } else if deps.needs_you.holds_open(session_id) {
        return Ok(SettleResponse {
            settled: false,
            reason: Some(WAITS.into()),
        });
    } else {
        session.settle(session_id, by).await?;
    }
    Ok(SettleResponse {
        settled,
        reason: None,
    })
}

/// What a rule asks for, by its own stored payload: `Err` when `settled` is
/// anything but yes or no.
pub(crate) fn wanted(stored: Option<&Value>) -> Result<bool, String> {
    match stored.map(|payload| &payload["settled"]) {
        None | Some(Value::Null) => Ok(true),
        Some(Value::Bool(settled)) => Ok(*settled),
        Some(other) => Err(format!("`settled` must be true or false, got {other}")),
    }
}

/// A rule fires: only its own stored payload says which of the two, never the
/// event, and the conversation is its owner. The approval gate is asked now,
/// not only when the rule was made. With what was done, for the record.
pub(crate) async fn of_a_rule(
    deps: &Deps,
    owner: &str,
    stored: Option<&Value>,
    limited: bool,
) -> (Value, Result<(), String>) {
    let settled = match wanted(stored) {
        Ok(settled) => settled,
        Err(refused) => return (Value::Null, Err(refused)),
    };
    let call = json!({ "session_id": owner, "settled": settled });
    let allowed =
        crate::functions::observe::approval_allows_unattended(deps, ID, owner, &call, limited);
    if let Err(refused) = allowed.await {
        return (call, Err(refused));
    }
    let done = match run(deps, owner, settled, "rule").await {
        Ok(answer) => answer.reason.map_or(Ok(()), Err),
        Err(error) => Err(error.to_string()),
    };
    (call, done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::side_chat::tests::{Fake, MAIN};
    use crate::types::turn::FunctionPolicy;

    const SETTLE: &str = "session::settle";
    const REOPEN: &str = "session::reopen";

    fn asked(payload: Value) -> SettleRequest {
        serde_json::from_value(payload).unwrap()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn settles_and_opens_the_conversation_that_calls() {
        let fake = Fake::with_conversation().await;
        let answer = handle(&fake.deps, asked(json!({ "session_id": MAIN })))
            .await
            .unwrap();
        assert!(answer.settled);
        assert_eq!(
            fake.calls_to(SETTLE),
            [json!({ "session_id": MAIN, "by": "agent" })]
        );
        let back = json!({ "session_id": MAIN, "settled": false });
        assert!(!handle(&fake.deps, asked(back)).await.unwrap().settled);
        assert_eq!(fake.calls_to(REOPEN), [json!({ "session_id": MAIN })]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stays_open_while_something_waits_for_the_person() {
        let fake = Fake::with_conversation().await;
        fake.deps.needs_you.wait_in_tests(MAIN);
        let answer = handle(&fake.deps, asked(json!({ "session_id": MAIN })))
            .await
            .unwrap();
        assert_eq!(
            (answer.settled, answer.reason.as_deref()),
            (false, Some(WAITS))
        );
        assert_eq!(
            of_a_rule(&fake.deps, MAIN, None, true).await.1,
            Err(WAITS.into())
        );
        assert!(fake.calls_to(SETTLE).is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_rule_settles_its_owner_whatever_its_payload_names() {
        let fake = Fake::with_conversation().await;
        let stored = json!({ "session_id": "s_other", "by": "person" });
        let (record, done) = of_a_rule(&fake.deps, MAIN, Some(&stored), true).await;
        assert_eq!(done, Ok(()));
        assert_eq!(record, json!({ "session_id": MAIN, "settled": true }));
        assert_eq!(
            fake.calls_to(SETTLE),
            [json!({ "session_id": MAIN, "by": "rule" })]
        );
        let stored = json!({ "settled": false });
        assert_eq!(
            of_a_rule(&fake.deps, MAIN, Some(&stored), true).await.1,
            Ok(())
        );
        assert_eq!(fake.calls_to(REOPEN).len(), 1);
        let stored = json!({ "settled": "false" });
        assert!(
            of_a_rule(&fake.deps, MAIN, Some(&stored), true)
                .await
                .1
                .is_err()
        );
        assert_eq!(fake.calls_to(SETTLE).len(), 1);
    }

    // Prevents: an agent that names somebody else's conversation settling it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agents_call_is_about_its_own_conversation() {
        let fake = Fake::with_conversation().await;
        let engine = fake.deps.engine().await;
        let policy = crate::policy::CompiledPolicy::from(Some(&FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        }));
        for (function, reaches) in [(ID, true), (SETTLE, false), (REOPEN, false)] {
            let arguments = json!({ "session_id": "s_other" });
            crate::functions::observe::invoke(
                &fake.deps, &engine, &policy, function, None, &arguments, MAIN, false, None,
            )
            .await;
            let calls = fake.calls_to(function);
            assert_eq!(calls.len(), usize::from(reaches), "{function}");
            assert!(calls.iter().all(|call| call["session_id"] == MAIN));
        }
    }
}
