//! Who is calling: an agent, by the mark that the harness puts on the calls it
//! makes for one, or a program, by the name it gave itself. A name is only a
//! claim: it sorts ids and is no permission.

use iii_sdk::current_invocation;
use serde_json::Value;

/// What the harness writes in the metadata of a call it makes for an agent.
const MARK: &str = "__harness_session";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    /// Its chat, if the mark names one.
    Agent(Option<String>),
    Program(String),
}

impl Caller {
    pub fn now() -> Self {
        let call = current_invocation();
        let metadata = call.as_ref().and_then(|call| call.metadata.clone());
        let name = call.and_then(|call| call.caller?.worker_name);
        Self::of(metadata.as_ref(), name.as_deref())
    }

    fn of(metadata: Option<&Value>, name: Option<&str>) -> Self {
        match metadata.map_or(&Value::Null, |metadata| &metadata[MARK]) {
            Value::Null => Self::Program(name.unwrap_or_default().to_string()),
            mark => Self::Agent(mark.as_str().map(str::to_string)),
        }
    }

    pub fn is_agent(&self) -> bool {
        matches!(self, Self::Agent(_))
    }

    /// The beginning of every id of this sender.
    pub fn sender(&self) -> String {
        match self {
            Self::Agent(chat) => format!("chat:{}", chat.as_deref().unwrap_or_default()),
            Self::Program(name) => format!("program:{name}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_mark_says_that_it_is_an_agent_whatever_the_name() {
        let marked = json!({ MARK: "s_1" });
        let agent = Caller::of(Some(&marked), Some("browser:1"));
        assert_eq!(agent, Caller::Agent(Some("s_1".into())));
        let unnamed = json!({ MARK: true });
        assert_eq!(Caller::of(Some(&unnamed), None), Caller::Agent(None));
        let program = Caller::of(Some(&json!({})), Some("cron"));
        assert_eq!(program, Caller::Program("cron".into()));
    }

    #[test]
    fn a_program_cannot_pass_for_a_chat() {
        let program = Caller::Program("chat:s_1".into());
        assert_ne!(program.sender(), Caller::Agent(Some("s_1".into())).sender());
    }
}
