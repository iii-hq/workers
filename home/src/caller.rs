//! Who is calling.
//!
//! The harness marks the calls it makes for an agent with the agent's chat,
//! in metadata that agents cannot write. The workers that run code an agent
//! wrote make its calls under their own name, which the engine says. An agent
//! that runs outside iii has neither, and says its chat in `session_id`: that
//! can make a call an agent's, never a person's. Any other call is the
//! person's: whoever reaches the engine directly is trusted by it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

use crate::bus::{Bus, Outgoing};
use crate::model::{By, DeviceName, Who};
use crate::refusal::{Refusal, bad_op};

/// What the harness writes in the metadata of a call it makes for an agent.
const STAMP: &str = "__harness_session";
/// The workers whose calls are made by code that an agent wrote.
const RUN_CODE: [&str; 2] = ["code-runner", "sandbox-code-runner"];
/// The harness of a chat is known quickly or not at all: nobody waits for it.
const ASK: Duration = Duration::from_secs(2);
/// Characters in a chat's id.
const MAX_SESSION: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caller {
    pub agent: bool,
    /// The agent's chat, as far as it is known.
    pub session: Option<String>,
}

impl Caller {
    /// Of the call being served, which says `session_id`.
    pub fn now(said: Option<&str>) -> Result<Self, Refusal> {
        let call = iii_sdk::current_invocation();
        let metadata = call.as_ref().and_then(|call| call.metadata.as_ref());
        let caller = call.as_ref().and_then(|call| call.caller.as_ref());
        let worker = caller.and_then(|caller| caller.worker_name.as_deref());
        Self::of(metadata, worker, said)
    }

    fn of(
        metadata: Option<&Value>,
        worker: Option<&str>,
        said: Option<&str>,
    ) -> Result<Self, Refusal> {
        let said = said.map(str::trim).filter(|said| !said.is_empty());
        if said.is_some_and(|said| {
            said.chars().count() > MAX_SESSION || said.contains(char::is_whitespace)
        }) {
            return Err(bad_op("session_id is no chat's id"));
        }
        let stamp = metadata.map_or(&Value::Null, |metadata| &metadata[STAMP]);
        if let (Some(stamped), Some(said)) = (stamp.as_str(), said)
            && stamped != said
        {
            return Err(bad_op(
                "session_id is another chat's; leave it out, yours is known",
            ));
        }
        Ok(Self {
            agent: !stamp.is_null()
                || said.is_some()
                || worker.is_some_and(|worker| RUN_CODE.contains(&worker)),
            session: stamp.as_str().or(said).map(str::to_string),
        })
    }

    /// The mark for a call made on this caller's behalf: a worker that keeps
    /// something from agents keeps it from them here too.
    pub fn mark(&self) -> Option<Value> {
        let session = self.session.as_ref().map_or(json!(true), |id| json!(id));
        self.agent.then(|| json!({ STAMP: session }))
    }
}

/// Knows which harness each chat runs in.
pub struct Harnesses {
    bus: Arc<dyn Bus>,
    known: Mutex<HashMap<String, String>>,
}

impl Harnesses {
    pub fn new(bus: Arc<dyn Bus>) -> Self {
        Self {
            bus,
            known: Mutex::default(),
        }
    }

    /// `caller` as a change names it, on `device`.
    pub async fn by(&self, caller: &Caller, device: Option<DeviceName>) -> By {
        let harness = match &caller.session {
            Some(session) => self.of(session).await,
            None => None,
        };
        By {
            kind: if caller.agent {
                Who::Agent
            } else {
                Who::Person
            },
            device,
            session_id: caller.session.clone(),
            harness,
        }
    }

    async fn of(&self, session: &str) -> Option<String> {
        let known = || self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(harness) = known().get(session) {
            return Some(harness.clone());
        }
        let ask = Outgoing::new("session::get", json!({ "session_id": session }), ASK);
        let answer = self.bus.call(ask).await.ok()?;
        let harness = harness_of(&answer["meta"])?;
        let mut known = known();
        // Chats come and go for as long as the worker runs.
        if known.len() >= 1000 {
            known.clear();
        }
        known.insert(session.to_string(), harness.clone());
        Some(harness)
    }
}

/// The harness of a chat, as `session-manager` reads it. `None`: there is no
/// such chat.
fn harness_of(meta: &Value) -> Option<String> {
    let meta = meta.as_object()?;
    let text = |value: Option<&Value>| {
        let text = value?.as_str()?;
        (!text.is_empty()).then(|| text.to_string())
    };
    let agent = || text(meta.get("metadata")?.get("agent"));
    let harness = text(meta.get("harness")).or_else(agent);
    Some(harness.unwrap_or_else(|| "iii".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(metadata: Value, said: Option<&str>) -> Result<Caller, Refusal> {
        Caller::of(Some(&metadata), Some("iii-app"), said)
    }

    #[test]
    fn an_agent_is_one_by_its_mark_whatever_it_says() {
        let marked = json!({ "__harness_session": "s-1" });
        for said in [None, Some("s-1"), Some("")] {
            let caller = of(marked.clone(), said).unwrap();
            assert!(caller.agent);
            assert_eq!(caller.session.as_deref(), Some("s-1"));
            assert_eq!(caller.mark(), Some(marked.clone()));
        }
        assert!(of(marked, Some("s-2")).is_err(), "nobody is another chat");
        let nameless = of(json!({ "__harness_session": true }), None).unwrap();
        assert!(nameless.agent && nameless.session.is_none());
        assert_eq!(nameless.mark(), Some(json!({ "__harness_session": true })));
    }

    #[test]
    fn who_says_a_chat_is_an_agent_and_who_says_none_is_the_person() {
        let said = of(json!({ "other": 1 }), Some(" s-3 ")).unwrap();
        assert!(said.agent);
        assert_eq!(said.session.as_deref(), Some("s-3"));
        for nothing in [None, Some(""), Some(" ")] {
            let person = of(json!({}), nothing).unwrap();
            assert_eq!(person, Caller::default());
            assert_eq!(person.mark(), None);
        }
        let runs_code = Caller::of(None, Some("code-runner"), None).unwrap();
        assert!(runs_code.agent && runs_code.session.is_none());
        for wrong in ["two words".to_string(), "x".repeat(201)] {
            assert!(of(json!({}), Some(&wrong)).is_err());
        }
    }

    #[test]
    fn a_chat_runs_in_the_harness_its_record_names() {
        let of = |meta: Value| harness_of(&meta);
        assert_eq!(of(json!({ "harness": "codex" })).as_deref(), Some("codex"));
        let before = json!({ "metadata": { "agent": "claude-code" } });
        assert_eq!(of(before).as_deref(), Some("claude-code"));
        assert_eq!(of(json!({ "harness": "" })).as_deref(), Some("iii"));
        assert_eq!(of(Value::Null), None);
    }
}
