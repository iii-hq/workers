//! Who is calling. The harness marks the calls it makes for an agent with the
//! agent's conversation, and the baggage of a turn goes along with every call
//! made in it, through other workers too; agents can't write either. An agent
//! that runs outside iii says its conversation in the payload. A call with none
//! of the three is the person's, by their app: whoever reaches the engine
//! directly is trusted by it.

use serde_json::Value;

use crate::widgets::error::{Res, bad, codes, refuse};

/// What the harness writes in the metadata of a call it makes for an agent.
const STAMP: &str = "__harness_session";
/// What the harness puts in the baggage of a turn.
const TURN: &str = "iii.session.id";
/// What an agent outside iii says, in the payload.
pub const SAYS: &str = "session_id";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caller {
    /// The conversation that calls, as far as it is known.
    pub session: Option<String>,
    /// An agent, whether or not its conversation is known.
    pub agent: bool,
}

impl Caller {
    /// Of a call that just came, with its payload.
    pub fn of_call(payload: &Value) -> Res<Self> {
        let call = iii_sdk::current_invocation();
        let (metadata, baggage) = call.map_or((None, None), |call| (call.metadata, call.baggage));
        Self::of(metadata.as_ref(), baggage.as_deref(), payload)
    }

    /// The conversation the harness made the call for, else the one whose turn is
    /// behind it, else the one the payload says, which may not differ from what is
    /// known.
    fn of(metadata: Option<&Value>, baggage: Option<&str>, payload: &Value) -> Res<Self> {
        let said = match &payload[SAYS] {
            Value::Null => None,
            Value::String(said) => Some(said.trim()).filter(|said| !said.is_empty()),
            _ => return Err(bad("`session_id` is a conversation's id, a string")),
        };
        if said.is_some_and(|said| said.len() > 200 || said.contains(char::is_whitespace)) {
            return Err(bad("this is no conversation's id"));
        }
        let stamp = metadata.map_or(&Value::Null, |metadata| &metadata[STAMP]);
        // A mark that names none is an agent's all the same, of nobody knows whom.
        let known = match stamp {
            Value::Null => baggage.and_then(turn_of),
            stamp => stamp.as_str().map(str::to_string),
        };
        if let (Some(known), Some(said)) = (&known, said)
            && known != said
        {
            return Err(refuse(
                codes::FORBIDDEN,
                "`session_id` is another conversation: leave it out, yours is known",
            ));
        }
        let session = known.or_else(|| said.map(str::to_string));
        Ok(Self {
            agent: !stamp.is_null() || session.is_some(),
            session,
        })
    }

    /// Whether the caller may see and change what `session` made: its own
    /// agent may, and the person.
    pub fn owns(&self, session: &str) -> bool {
        !self.agent || self.session.as_deref() == Some(session)
    }
}

/// The conversation whose turn a W3C baggage header names (`key=value;property,…`,
/// each value percent-encoded).
fn turn_of(baggage: &str) -> Option<String> {
    let mut members = baggage.split(',').filter_map(|member| {
        let member = member.split(';').next()?;
        let (key, value) = member.split_once('=')?;
        (key.trim() == TURN).then(|| decoded(value.trim()))
    });
    members.find(|session| !session.is_empty())
}

fn decoded(value: &str) -> String {
    let mut bytes = Vec::with_capacity(value.len());
    let mut rest = value.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let two = after.get(..2).filter(|_| first == b'%');
        let byte = two.and_then(|two| hex::decode(two).ok()?.pop());
        bytes.push(byte.unwrap_or(first));
        rest = if byte.is_some() { &after[2..] } else { after };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn nobody_speaks_for_another_conversation() {
        let of = |metadata: Value, payload: Value| Caller::of(Some(&metadata), None, &payload);
        let stamped = json!({ "__harness_session": "s-1" });
        for payload in [json!({}), json!({ "session_id": "s-1" }), json!(null)] {
            let agent = of(stamped.clone(), payload).unwrap();
            assert!(agent.agent && agent.owns("s-1") && !agent.owns("s-2"));
        }
        let other = of(stamped, json!({ "session_id": "s-2" }));
        assert_eq!(other.unwrap_err().code, codes::FORBIDDEN);
        // A mark that names no conversation is still an agent's.
        let marked = of(json!({ "__harness_session": true }), json!({})).unwrap();
        assert!(marked.agent && !marked.owns("s-1"));
    }

    /// Of a call that carries no mark, such as one an older harness or another
    /// worker makes in a turn.
    #[test]
    fn the_turn_behind_a_call_says_whose_it_is() {
        let of = |mark: Value, baggage: &str, payload: Value| {
            Caller::of(Some(&mark), Some(baggage), &payload)
        };
        let turn = "iii.function.id=harness%3A%3Aturn, iii.session.id=s%2D1;a=b,iii.message.id=m";
        for payload in [json!({}), json!({ "session_id": "s-1" })] {
            let agent = of(json!({}), turn, payload).unwrap();
            assert_eq!(agent.session.as_deref(), Some("s-1"));
            assert!(agent.agent && !agent.owns("s-2"));
        }
        let other = of(json!({}), turn, json!({ "session_id": "s-2" }));
        assert_eq!(other.unwrap_err().code, codes::FORBIDDEN);
        // An observer of s-2 that s-1's turn set off: the call is s-2's.
        let mark = json!({ "__harness_session": "s-2" });
        let set_off = of(mark, turn, json!({})).unwrap();
        assert!(set_off.owns("s-2") && !set_off.owns("s-1"));
        for nobody in ["", "iii.session.id=", "other=1", "iii.session.id"] {
            let person = of(json!({}), nobody, json!({})).unwrap();
            assert_eq!(person, Caller::default(), "{nobody}");
        }
        assert_eq!(decoded("a%2"), "a%2");
        assert_eq!(decoded("%zz%+1%41é"), "%zz%+1Aé");
    }

    #[test]
    fn who_says_a_conversation_is_an_agent_and_who_says_none_is_the_person() {
        let of = |payload: Value| Caller::of(Some(&json!({ "other": 1 })), None, &payload);
        let said = of(json!({ "session_id": " s-3 " })).unwrap();
        assert!(said.agent && said.owns("s-3") && !said.owns("s-1"));
        for nothing in [json!({}), json!({ "session_id": " " }), json!(null)] {
            let person = of(nothing).unwrap();
            assert_eq!(person, Caller::default());
            assert!(person.owns("s-1"));
        }
        for wrong in [json!("two words"), json!("x".repeat(201)), json!(7)] {
            assert!(of(json!({ "session_id": wrong })).is_err());
        }
    }
}
