//! Who is calling. The harness marks the calls it makes for an agent with the
//! agent's conversation; agents can't write that mark. An agent that runs
//! outside iii says its conversation in the payload, in any function it may
//! call. A call with neither is the person's: whoever reaches the engine
//! directly is trusted by it.

use std::future::Future;

use serde_json::Value;

use crate::error::{Res, bad, codes, refuse};
use crate::folder::model::{By, Who};

/// What the harness writes in the metadata of a call it makes for an agent.
const STAMP: &str = "__harness_session";
/// What an agent outside iii says, in the payload.
pub const SAYS: &str = "session_id";

tokio::task_local! {
    static SERVED: Caller;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caller {
    /// The conversation that calls, as far as it is known.
    session: Option<String>,
    /// An agent, whether or not its conversation is known.
    pub agent: bool,
    /// One of the harness's own, which reads a picture in an answer. Any other
    /// gets the answer as letters, and opens files with its own tools.
    pub sees: bool,
}

impl Caller {
    /// Of a call that just came, with its payload.
    pub fn of_call(payload: &Value) -> Res<Self> {
        let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
        Self::of(metadata.as_ref(), payload)
    }

    /// The engine's word for the conversation, else what the payload says. The
    /// two may not differ.
    fn of(metadata: Option<&Value>, payload: &Value) -> Res<Self> {
        let said = match &payload[SAYS] {
            Value::Null => None,
            Value::String(said) => Some(said.trim()).filter(|said| !said.is_empty()),
            _ => return Err(bad("`session_id` is a conversation's id, a string")),
        };
        if said.is_some_and(|said| said.len() > 200 || said.contains(char::is_whitespace)) {
            return Err(bad("this is no conversation's id"));
        }
        let stamp = metadata.map_or(&Value::Null, |metadata| &metadata[STAMP]);
        if let (Some(stamped), Some(said)) = (stamp.as_str(), said)
            && stamped != said
        {
            return Err(refuse(
                codes::FORBIDDEN,
                "`session_id` is another conversation: leave it out, yours is known",
            ));
        }
        Ok(Self {
            session: stamp.as_str().or(said).map(str::to_string),
            agent: !stamp.is_null() || said.is_some(),
            sees: !stamp.is_null(),
        })
    }

    /// Of the call being served.
    pub fn now() -> Self {
        SERVED.try_with(Clone::clone).unwrap_or_default()
    }

    /// Serves the call: [`Caller::now`] is this one in all of it.
    pub async fn serve<T>(self, work: impl Future<Output = T>) -> T {
        SERVED.scope(self, work).await
    }

    pub fn session(&self) -> Option<String> {
        self.session.clone()
    }

    /// Who wrote what comes with the call.
    pub fn by(&self) -> By {
        By {
            who: if self.agent { Who::Agent } else { Who::Person },
            name: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn nobody_speaks_for_another_conversation() {
        let of = |metadata: Value, payload: Value| Caller::of(Some(&metadata), &payload);
        let stamped = json!({ "__harness_session": "s-1" });
        for payload in [json!({}), json!({ "session_id": "s-1" }), json!(null)] {
            let agent = of(stamped.clone(), payload).unwrap();
            assert_eq!(agent.by().who, Who::Agent);
            assert_eq!(agent.session().as_deref(), Some("s-1"));
            assert!(agent.sees);
        }
        let other = of(stamped, json!({ "session_id": "s-2" }));
        assert_eq!(other.unwrap_err().code, codes::FORBIDDEN);
        // A mark that names no conversation is still an agent's.
        let marked = of(json!({ "__harness_session": true }), json!({})).unwrap();
        assert!(marked.agent && marked.session().is_none());
    }

    #[test]
    fn who_says_a_conversation_is_an_agent_and_who_says_none_is_the_person() {
        let of = |payload: Value| Caller::of(Some(&json!({ "other": 1 })), &payload);
        let said = of(json!({ "session_id": " s-3 " })).unwrap();
        assert_eq!(said.session().as_deref(), Some("s-3"));
        assert_eq!(said.by().who, Who::Agent);
        assert!(!said.sees);
        for nothing in [
            json!({}),
            json!({ "session_id": " " }),
            json!({ "session_id": null }),
        ] {
            assert_eq!(of(nothing).unwrap(), Caller::default());
        }
        assert_eq!(Caller::default().by().who, Who::Person);
        for wrong in [json!("two words"), json!("x".repeat(201)), json!(7)] {
            assert!(of(json!({ "session_id": wrong })).is_err());
        }
    }
}
