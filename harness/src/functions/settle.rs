//! `harness::settle` — an agent says that its own conversation is done.
//!
//! `session::settle` takes any conversation and stays with the person. This
//! one is always about the conversation that calls it: the turn loop stamps
//! the id, and a rule of the conversation (`harness::observe` with this as its
//! target) settles the one it belongs to, whatever its event says.
//!
//! It says no while something in it waits for the person, while a message of
//! theirs still waits its turn, and while it is pinned: a pin is theirs to take
//! off. A rule that fires then has had its event: it does not settle later by
//! itself.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;

pub const ID: &str = "harness::settle";

pub const DESC: &str = "Say that this conversation is done: it moves under Settled in the person's \
     list, nothing of it is touched, and the next message opens it again. \"Settle this\" means \
     this conversation, not a dispute. Only when the person asked for it, never on your own \
     initiative. Make it your last call. For \"once X happens, \
     settle\", set `target.function_id` to `harness::settle` in harness::observe with `once: true`. \
     No turn starts for it. `settled: false` opens it again. Only the main conversation, never a \
     sub-agent's or a side chat's.";

/// What a call answers while something waits.
pub const WAITS: &str = "Something in this conversation waits for the person, so it stays open";
/// What it answers while a message the person wrote is still queued or held.
pub const QUEUED: &str =
    "A message the person wrote still waits in this conversation, so it stays open";
/// What it answers for a pinned conversation.
pub const PINNED: &str =
    "The person pinned this conversation, so it stays open until they unpin it";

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
    } else if let Some(reason) = held_open(deps, &session, session_id).await? {
        return Ok(SettleResponse {
            settled: false,
            reason: Some(reason.into()),
        });
    } else {
        session.settle(session_id, by).await?;
    }
    Ok(SettleResponse {
        settled,
        reason: None,
    })
}

/// Why nobody but the person settles it now. What can't be read is an error, so
/// it stays open then too.
async fn held_open(
    deps: &Deps,
    session: &crate::clients::session::SessionClient,
    session_id: &str,
) -> Result<Option<&'static str>, HarnessError> {
    if deps.needs_you.holds_open(session_id) {
        return Ok(Some(WAITS));
    }
    let stored = session.stored(session_id).await?;
    if stored.is_some_and(|stored| stored.metadata.get("pinned").is_some_and(Value::is_object)) {
        return Ok(Some(PINNED));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let queued = crate::state::list_queued(&deps.iii, session_id, timeout).await?;
    // An observer's notice or a sub-agent's report is no wish of the person.
    let theirs = queued.iter().any(|row| row.written_at.is_some());
    Ok(theirs.then_some(QUEUED))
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

    // Prevents: a rule or an agent putting away what the person pinned, or a chat in
    // which a message of theirs was never answered.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pin_and_a_message_that_waits_keep_it_open() {
        async fn refused(fake: &Fake, reason: &str) {
            let answer = handle(&fake.deps, asked(json!({ "session_id": MAIN })))
                .await
                .unwrap();
            assert_eq!(
                (answer.settled, answer.reason.as_deref()),
                (false, Some(reason))
            );
            assert_eq!(
                of_a_rule(&fake.deps, MAIN, None, true).await.1,
                Err(reason.into())
            );
            assert!(fake.calls_to(SETTLE).is_empty());
        }
        let fake = Fake::with_conversation().await;
        let set = |value: Value| {
            let mut data = fake.data.lock().unwrap();
            data.sessions.get_mut(MAIN).unwrap()["metadata"]["pinned"] = value;
        };
        set(json!({ "at": 1, "position": 0.0 }));
        refused(&fake, PINNED).await;
        set(Value::Null);

        let queue = |written_at: Option<i64>| {
            let mut row = json!({ "id": "q_1", "session_id": MAIN, "entry_id": "e_1",
                "message": crate::side_chat::tests::user("and one more thing"), "queued_at": 1 });
            if let Some(at) = written_at {
                row["written_at"] = json!(at);
            }
            let key = (crate::state::QUEUE_SCOPE.into(), format!("{MAIN}/q_1"));
            fake.data.lock().unwrap().state.insert(key, row);
        };
        queue(Some(1));
        refused(&fake, QUEUED).await;
        // Opening it again is never held back.
        let back = json!({ "session_id": MAIN, "settled": false });
        assert!(
            handle(&fake.deps, asked(back))
                .await
                .unwrap()
                .reason
                .is_none()
        );
        // A sub-agent's report that waits is not the person's.
        queue(None);
        let answer = handle(&fake.deps, asked(json!({ "session_id": MAIN }))).await;
        assert!(answer.unwrap().settled);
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
