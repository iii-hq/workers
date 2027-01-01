//! Who a call is of: the agent of a conversation, or a person at one of the
//! worker's screens. It decides who has a page (`crate::holder`) and what the
//! screens show. It is no permission: a call says what it wants of itself.
//!
//! A conversation is named in three places, in this order: the harness names it
//! on a call it makes for one by itself, a turn carries it in the baggage of all
//! that it calls, also through another worker, and an agent in a shell has
//! nothing but `conversation_id`. That key and the order are of iii-hq/workers
//! #2875, by @JustYannicc.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::{CallRequest, IIIClient};
use opentelemetry::baggage::BaggageExt;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Notify;

/// Where the harness names the conversation of a call, in its metadata.
const STAMP: &str = "__harness_session";
/// What the baggage of a turn has of its conversation.
const SESSION: &str = "iii.session.id";
const SESSION_NAME: &str = "iii.session.name";

/// The name of a conversation is asked for again after this long.
const FRESH: Duration = Duration::from_secs(60);
/// A list waits this long for a name it never had.
const PATIENCE: Duration = Duration::from_secs(1);
/// How far up the conversation is looked for that a person has on their screen.
pub const MAX_PARENTS: usize = 8;
/// Conversations whose names are remembered.
const MAX_KNOWN: usize = 500;

/// A conversation as a person knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Conversation {
    /// The one a person can open: for a sub-agent or a side chat, the one it is
    /// part of.
    pub id: String,
    /// Not there when it has none, or none is known yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Conversation {
    pub fn unnamed(id: &str) -> Self {
        Self {
            id: id.to_string(),
            name: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caller {
    /// A person, and no agent.
    pub person: bool,
    /// The conversation the call names.
    pub conversation: Option<String>,
    name: Option<String>,
}

impl Caller {
    /// Who the call of now is of. Read it in the handler's own task: one that is
    /// spawned has no call. `person`: it says that it is a person's. One with a
    /// conversation is of its agent, whatever it says.
    pub fn of_call(person: bool, input: Option<&str>) -> Self {
        let named = |id: &str| Some(id.trim().to_string()).filter(|id| !id.is_empty());
        let call = iii_sdk::current_invocation();
        let stamp = call
            .as_ref()
            .and_then(|call| named(call.metadata.as_ref()?.get(STAMP)?.as_str()?));
        let context = opentelemetry::Context::current();
        let carried = |key: &str| named(context.baggage().get(key)?.as_str());
        let turn = carried(SESSION);
        // The name is of the turn's conversation, which may be another one.
        let name = turn
            .as_ref()
            .filter(|turn| stamp.as_ref().is_none_or(|stamp| stamp == *turn));
        let name = name.and_then(|_| carried(SESSION_NAME));
        let agent = stamp.or(turn);
        Self {
            person: person && agent.is_none(),
            conversation: agent.or_else(|| input.and_then(named)),
            name,
        }
    }
}

struct Known {
    /// None: `session::get` never told.
    seen: Option<Conversation>,
    /// What a call said, which may be the name of a sub-agent.
    said: Option<String>,
    /// When it was last asked for.
    asked: Option<Instant>,
}

/// The names of conversations, asked of `session::get`.
#[derive(Default)]
pub struct Names {
    known: Mutex<HashMap<String, Known>>,
    /// One is another than before.
    pub changed: Notify,
}

impl Names {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Known>> {
        self.known.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// What a call says of its own conversation.
    pub fn said(&self, caller: &Caller) {
        let Some(id) = &caller.conversation else {
            return;
        };
        let mut known = self.lock();
        if known.len() >= MAX_KNOWN && !known.contains_key(id) {
            known.clear();
        }
        let known = known.entry(id.clone()).or_insert(Known {
            seen: None,
            said: None,
            asked: None,
        });
        if caller.name.is_some() {
            known.said.clone_from(&caller.name);
        }
    }

    /// The conversation as far as it is known now.
    pub fn of(&self, id: &str) -> Conversation {
        let known = self.lock();
        let Some(known) = known.get(id) else {
            return Conversation::unnamed(id);
        };
        known.seen.clone().unwrap_or_else(|| Conversation {
            id: id.to_string(),
            name: known.said.clone(),
        })
    }

    /// Those of these whose name is asked for now, and nobody asks again for a
    /// while.
    fn due(&self, ids: impl Iterator<Item = String>) -> Vec<(String, bool)> {
        let mut known = self.lock();
        let now = Instant::now();
        let mut due = Vec::new();
        for id in ids {
            let known = known.entry(id.clone()).or_insert(Known {
                seen: None,
                said: None,
                asked: None,
            });
            if known.asked.is_none_or(|asked| now - asked >= FRESH) {
                due.push((id, known.asked.is_none()));
                known.asked = Some(now);
            }
        }
        due
    }

    /// Ask for the names of these, each at most once a minute. Back once those
    /// that were never asked for are there, or soon.
    pub async fn look_up(self: &Arc<Self>, iii: &IIIClient, ids: Vec<String>) {
        let mut first = Vec::new();
        for (id, is_first) in self.due(ids.into_iter()) {
            let (names, iii) = (self.clone(), iii.clone());
            let asked = tokio::spawn(async move {
                let get = |id: String| {
                    let get = CallRequest {
                        timeout_ms: Some(5_000),
                        ..CallRequest::new("session::get", json!({ "session_id": id }))
                    };
                    let iii = iii.clone();
                    async move { iii.call(get).await.ok() }
                };
                let Some(seen) = on_screen(&id, get).await else {
                    return;
                };
                let before = names.of(&id);
                if let Some(known) = names.lock().get_mut(&id) {
                    known.seen = Some(seen);
                }
                if names.of(&id) != before {
                    names.changed.notify_one();
                }
            });
            if is_first {
                first.push(asked);
            }
        }
        let _ = tokio::time::timeout(PATIENCE, futures::future::join_all(first)).await;
    }
}

#[cfg(test)]
impl Names {
    /// As if `session::get` had told.
    pub fn is_seen_as(&self, id: &str, seen: Conversation) {
        let known = Known {
            seen: Some(seen),
            said: None,
            asked: None,
        };
        self.lock().insert(id.to_string(), known);
    }

    pub fn is_asked_for(&self, id: &str) -> bool {
        let known = self.lock();
        known.get(id).is_some_and(|known| known.asked.is_some())
    }
}

/// The conversation a person sees for `id`: the one that a sub-agent or a side
/// chat is part of, or itself. None when that is not known.
async fn on_screen<F: Future<Output = Option<Value>>>(
    id: &str,
    get: impl Fn(String) -> F,
) -> Option<Conversation> {
    let mut id = id.to_string();
    for _ in 0..MAX_PARENTS {
        let session = get(id.clone()).await?;
        let meta = session.get("meta")?;
        // As session-manager reads them (`session-manager/src/archive.rs`).
        let parent = ["parent_session_id", "side_chat_of"]
            .iter()
            .find_map(|key| {
                let parent = meta.pointer(&format!("/metadata/{key}"))?.as_str()?;
                (!parent.is_empty()).then(|| parent.to_string())
            });
        match parent {
            Some(parent) => id = parent,
            None => {
                let title = meta["title"].as_str().map(str::trim);
                let name = title.filter(|title| !title.is_empty()).map(str::to_string);
                return Some(Conversation { id, name });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use opentelemetry::KeyValue;
    use opentelemetry::trace::FutureExt;

    use super::*;

    async fn called(
        metadata: Option<Value>,
        baggage: &[(&'static str, &'static str)],
        person: bool,
        input: Option<&str>,
    ) -> Caller {
        let call = iii_sdk::InvocationCtx {
            function_id: "browser::act".to_string(),
            invocation_id: "i1".to_string(),
            caller: None,
            activation: None,
            observe_depth: 0,
            metadata,
            traceparent: None,
            baggage: None,
        };
        let baggage = baggage
            .iter()
            .map(|(key, value)| KeyValue::new(*key, *value));
        let context = opentelemetry::Context::new().with_baggage(baggage);
        iii_sdk::scope(call, async { Caller::of_call(person, input) })
            .with_context(context)
            .await
    }

    #[tokio::test]
    async fn a_conversation_is_an_agents_whatever_the_call_says() {
        let turn = [(SESSION, "s_2"), (SESSION_NAME, "Checkout redesign")];
        let stamp = || Some(json!({ STAMP: "s_1" }));
        let agent = |id: &str, name: Option<&str>| Caller {
            person: false,
            conversation: Some(id.to_string()),
            name: name.map(str::to_string),
        };
        for person in [false, true] {
            assert_eq!(
                called(stamp(), &turn, person, Some("s_3")).await,
                agent("s_1", None)
            );
            assert_eq!(
                called(None, &turn, person, Some("s_3")).await,
                agent("s_2", Some("Checkout redesign"))
            );
        }
        assert_eq!(
            called(None, &[], false, Some(" s_3 ")).await,
            agent("s_3", None)
        );
        assert_eq!(called(None, &[], false, None).await, Caller::default());
        assert_eq!(
            called(None, &[(SESSION, "")], false, Some("")).await,
            Caller::default()
        );
        // A screen that stands beside a conversation names it.
        let person = called(None, &[], true, Some("s_3")).await;
        assert!(person.person && person.conversation.as_deref() == Some("s_3"));
    }

    #[tokio::test]
    async fn a_sub_agent_goes_by_the_conversation_on_screen() {
        let seen = async |id: &str| {
            on_screen(id, |id| async move {
                let (title, metadata) = match id.as_str() {
                    "chat" => ("Checkout redesign", json!({ "parent_session_id": "" })),
                    "side" => ("Prices", json!({ "side_chat_of": "chat" })),
                    "agent" => ("Look at the form", json!({ "parent_session_id": "side" })),
                    "new" => (" ", Value::Null),
                    "orphan" => ("", json!({ "parent_session_id": "gone" })),
                    "loop" => ("", json!({ "parent_session_id": "loop" })),
                    "slow" => return None,
                    _ => return Some(Value::Null),
                };
                Some(json!({ "meta": { "title": title, "metadata": metadata } }))
            })
            .await
        };
        for id in ["chat", "side", "agent"] {
            let chat = seen(id).await.expect(id);
            assert_eq!(
                (chat.id.as_str(), chat.name.as_deref()),
                ("chat", Some("Checkout redesign"))
            );
        }
        assert_eq!(seen("new").await, Some(Conversation::unnamed("new")));
        for id in ["gone", "orphan", "loop", "slow"] {
            assert_eq!(seen(id).await, None, "{id}");
        }
    }

    #[test]
    fn a_name_is_asked_for_once_a_minute_and_said_until_then() {
        let names = Names::default();
        let caller = Caller {
            person: false,
            conversation: Some("s_1".to_string()),
            name: Some("Checkout redesign".to_string()),
        };
        names.said(&caller);
        assert_eq!(names.of("s_1").name.as_deref(), Some("Checkout redesign"));
        assert_eq!(names.of("s_2"), Conversation::unnamed("s_2"));
        let ask = || names.due(["s_1".to_string()].into_iter());
        assert_eq!(ask(), [("s_1".to_string(), true)]);
        assert_eq!(ask(), []);
        names.lock().get_mut("s_1").unwrap().asked = Instant::now().checked_sub(FRESH);
        assert_eq!(ask(), [("s_1".to_string(), false)]);
    }
}
