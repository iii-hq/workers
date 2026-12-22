//! Who asks, when it matters: a person decides, an agent proposes.
//!
//! The harness marks the calls it makes for an agent with the agent's chat
//! (`__harness_session`), in the call's metadata, which an agent cannot write.
//! A call without the mark is a person's (an app, the console, the CLI) or a
//! worker's, and has no limit here.

use async_trait::async_trait;
use serde_json::{Value, json};

use crate::SentinelError;
use crate::store::Actor;

/// What the harness writes in the metadata of a call it makes for an agent's chat.
pub const SESSION_STAMP: &str = "__harness_session";

/// Agents' investigations running at the same time, all their chats together.
pub const AGENTS_AT_ONCE: u64 = 3;
/// Agents' investigations opened within an hour.
pub const AGENTS_PER_HOUR: u64 = 12;

/// The agent whose call is being served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    /// Its chat. Empty when the mark names none.
    pub session_id: String,
}

impl Agent {
    pub fn of(metadata: Option<&Value>) -> Option<Self> {
        match metadata.map_or(&Value::Null, |metadata| &metadata[SESSION_STAMP]) {
            Value::Null => None,
            session => Some(Self {
                session_id: session.as_str().unwrap_or_default().to_string(),
            }),
        }
    }

    /// Of the call being served. Read it before the first `await` or inside
    /// the handler's own future: a spawned task no longer knows its call.
    pub fn calling() -> Option<Self> {
        let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
        Self::of(metadata.as_ref())
    }

    /// Its decision, as the history has it.
    pub fn decides(&self, by_person: bool) -> Actor {
        Actor::Asked {
            session_id: self.session_id.clone(),
            by_person,
        }
    }

    /// What an investigation it opened says in `requested_by`.
    pub fn mark(&self) -> String {
        format!("{AGENT_MARK}{}", self.session_id)
    }
}

pub const AGENT_MARK: &str = "agent:";

/// What approval-gate answers for a call of an agent's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The person is not asked: they said so for this function, for the chat,
    /// or in the engine's rules.
    Allow,
    /// The person is asked each time, before the call runs.
    Asks,
    Deny,
}

#[async_trait]
pub trait Gate: Send + Sync {
    /// `None` when no approval-gate runs.
    async fn verdict(
        &self,
        session_id: &str,
        function_id: &str,
        arguments: &Value,
    ) -> Result<Option<Verdict>, SentinelError>;
}

/// Whether `asker` may take a decision that is a person's, and as whom the
/// history has it. A person may. An agent may once the person had the say:
/// approval-gate holds its call until they answer, so a call that gets here
/// was approved, or is one they said they need not be asked about. Without the
/// gate nobody was asked.
pub async fn may_decide(
    gate: &dyn Gate,
    asker: Option<&Agent>,
    function_id: &str,
    arguments: &Value,
) -> Result<Actor, SentinelError> {
    let Some(agent) = asker else {
        return Ok(Actor::Console);
    };
    match gate
        .verdict(&agent.session_id, function_id, arguments)
        .await
    {
        Ok(Some(verdict @ (Verdict::Allow | Verdict::Asks))) => {
            Ok(agent.decides(verdict == Verdict::Asks))
        }
        Ok(Some(Verdict::Deny)) => Err(refused("this engine's rules keep it from agents")),
        Ok(None) => Err(refused(
            "no approval-gate runs on this engine, so nobody could be asked",
        )),
        Err(error) => {
            tracing::warn!(%error, "could not ask approval-gate about an agent's decision");
            Err(refused("approval-gate did not answer"))
        }
    }
}

fn refused(why: &str) -> SentinelError {
    SentinelError::Forbidden(format!(
        "closing or silencing a problem is a person's decision, and {why}. Nothing was changed: \
         ask the person to do it in Sentinel"
    ))
}

/// Reads an answer of `approval::evaluate`.
pub fn verdict_of(answer: &Value) -> Option<Verdict> {
    match answer["verdict"].as_str()? {
        "allow" => Some(Verdict::Allow),
        "needs_approval" => Some(Verdict::Asks),
        _ => Some(Verdict::Deny),
    }
}

/// The question `approval::evaluate` takes.
pub fn question(session_id: &str, function_id: &str, arguments: &Value) -> Value {
    json!({ "session_id": session_id, "function_id": function_id, "arguments": arguments })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeGate(Result<Option<Verdict>, ()>);

    #[async_trait]
    impl Gate for FakeGate {
        async fn verdict(
            &self,
            session_id: &str,
            function_id: &str,
            arguments: &Value,
        ) -> Result<Option<Verdict>, SentinelError> {
            assert_eq!(
                (session_id, function_id),
                ("s_1", "sentinel::groups::resolve")
            );
            assert_eq!(arguments["group_id"], "grp_1");
            self.0
                .map_err(|()| SentinelError::dependency("approval::evaluate: timeout"))
        }
    }

    async fn decides(
        asker: Option<Agent>,
        gate: Result<Option<Verdict>, ()>,
    ) -> Result<Actor, String> {
        may_decide(
            &FakeGate(gate),
            asker.as_ref(),
            "sentinel::groups::resolve",
            &json!({ "group_id": "grp_1" }),
        )
        .await
        .map_err(|error| error.to_string())
    }

    fn agent() -> Option<Agent> {
        Agent::of(Some(&json!({ "__harness_session": "s_1" })))
    }

    #[test]
    fn the_harness_says_whose_call_it_is_and_the_payload_does_not() {
        assert_eq!(Agent::of(None), None);
        assert_eq!(Agent::of(Some(&json!({ "session_id": "s_1" }))), None);
        assert_eq!(agent().unwrap().session_id, "s_1");
        // A mark that names no chat is still an agent's.
        let nameless = Agent::of(Some(&json!({ "__harness_session": 7 })));
        assert_eq!(nameless.unwrap().session_id, "");
    }

    #[tokio::test]
    async fn a_person_is_not_asked_whether_a_person_agrees() {
        for gate in [Ok(None), Ok(Some(Verdict::Deny)), Err(())] {
            assert_eq!(decides(None, gate).await, Ok(Actor::Console));
        }
    }

    #[tokio::test]
    async fn an_agent_closes_nothing_a_person_had_no_say_in() {
        for gate in [Ok(None), Ok(Some(Verdict::Deny)), Err(())] {
            let refusal = decides(agent(), gate).await.unwrap_err();
            assert!(refusal.contains("a person's decision"), "{refusal}");
            assert!(refusal.contains("Nothing was changed"), "{refusal}");
        }
        for (gate, by_person) in [(Verdict::Asks, true), (Verdict::Allow, false)] {
            let by = Actor::Asked {
                session_id: "s_1".into(),
                by_person,
            };
            assert_eq!(decides(agent(), Ok(Some(gate))).await, Ok(by));
        }
    }

    #[test]
    fn a_verdict_nobody_knows_is_a_no() {
        for (said, verdict) in [
            ("allow", Verdict::Allow),
            ("needs_approval", Verdict::Asks),
            ("deny", Verdict::Deny),
            ("later", Verdict::Deny),
        ] {
            assert_eq!(verdict_of(&json!({ "verdict": said })), Some(verdict));
        }
        assert_eq!(verdict_of(&json!({})), None);
    }
}
