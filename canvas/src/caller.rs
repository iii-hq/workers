//! Who is calling. The harness marks the calls it makes for an agent with the
//! agent's conversation; agents can't write that mark. An agent that runs
//! outside iii says its conversation in the payload.

use serde_json::Value;

use crate::error::{Res, codes, refuse};
use crate::folder::model::{By, Who};

/// What the harness writes in the metadata of a call it makes for an agent.
const STAMP: &str = "__harness_session";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caller {
    /// The conversation the engine says it is.
    pub stamped: Option<String>,
    /// An agent, whether or not its conversation is known.
    pub agent: bool,
}

impl Caller {
    /// Of the call being served.
    pub fn now() -> Self {
        let metadata = iii_sdk::current_invocation().and_then(|call| call.metadata);
        Self::of(metadata.as_ref())
    }

    fn of(metadata: Option<&Value>) -> Self {
        match metadata.map_or(&Value::Null, |metadata| &metadata[STAMP]) {
            Value::Null => Self::default(),
            session => Self {
                stamped: session.as_str().map(str::to_string),
                agent: true,
            },
        }
    }

    /// The conversation that calls: the engine's word for it, else what the
    /// payload says. The two may not differ.
    pub fn session(&self, said: Option<&str>) -> Res<Option<String>> {
        let said = said.map(str::trim).filter(|said| !said.is_empty());
        if said.is_some_and(|said| said.len() > 200 || said.contains(char::is_whitespace)) {
            return Err(crate::error::bad("this is no conversation's id"));
        }
        match (&self.stamped, said) {
            (Some(stamped), Some(said)) if stamped != said => Err(refuse(
                codes::FORBIDDEN,
                "`session_id` is another conversation: leave it out, yours is known",
            )),
            (Some(session), _) => Ok(Some(session.clone())),
            (None, said) => Ok(said.map(str::to_string)),
        }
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
        let agent = Caller::of(Some(&json!({ "__harness_session": "s-1" })));
        assert_eq!(agent.by().who, Who::Agent);
        assert_eq!(agent.session(None).unwrap().as_deref(), Some("s-1"));
        assert_eq!(agent.session(Some("s-1")).unwrap().as_deref(), Some("s-1"));
        assert_eq!(
            agent.session(Some("s-2")).unwrap_err().code,
            codes::FORBIDDEN
        );
        let person = Caller::of(Some(&json!({ "other": 1 })));
        assert_eq!(person, Caller::of(None));
        assert_eq!(
            person.session(Some(" s-3 ")).unwrap().as_deref(),
            Some("s-3")
        );
        assert_eq!(person.session(Some(" ")).unwrap(), None);
        assert!(person.session(Some("two words")).is_err());
        // A mark that names no conversation is still an agent's.
        assert!(Caller::of(Some(&json!({ "__harness_session": true }))).agent);
    }
}
