//! Whose chat a call comes from, as far as it matters to who uses a device. A
//! sub-agent and a side chat are part of another chat, so they count as it.
//!
//! What a call says of its chat is no proof. It decides who waits for whom, and
//! never who may see or do something.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Chat {
    pub id: String,
    /// What the person calls it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// It is known which chat this is. A session that couldn't be looked up may
    /// be part of any: it keeps nobody waiting, and waits for whoever uses a
    /// device.
    #[serde(skip)]
    #[schemars(skip)]
    pub certain: bool,
}

impl Chat {
    /// A session whose chat isn't known.
    pub fn unknown(session: String) -> Self {
        Self {
            id: session,
            name: None,
            certain: false,
        }
    }

    /// The chat in words, for the agent of another one.
    pub fn called(&self) -> String {
        match &self.name {
            Some(name) => format!("the chat '{name}'"),
            None => "another chat".to_string(),
        }
    }
}

/// The session that makes this call: the harness names it on the call itself,
/// or in the baggage of its turn. Read it in the handler's own task, before
/// anything is awaited.
pub fn calling_session() -> Option<String> {
    use opentelemetry::baggage::BaggageExt;
    let named = |id: &str| Some(id.trim().to_string()).filter(|id| !id.is_empty());
    let on_the_call = iii_sdk::current_invocation()
        .and_then(|call| named(call.metadata?.get("__harness_session")?.as_str()?));
    on_the_call.or_else(|| {
        let context = opentelemetry::Context::current();
        named(context.baggage().get("iii.session.id")?.as_ref())
    })
}

/// How long a call waits, over all the parents asked, to learn whose it is.
const LOOKUP_WITHIN: Duration = Duration::from_secs(2);
/// How far up a sub-agent looks.
const MAX_PARENTS: usize = 8;
/// So many sessions are remembered.
const REMEMBERED: usize = 1_000;
/// For so long: a chat can be renamed.
const KNOWN_FOR: Duration = Duration::from_secs(10 * 60);
/// A slow session-manager must not hold up every step of an agent.
const FAILED_FOR: Duration = Duration::from_secs(30);

/// Finds the chat a session is part of.
pub struct Chats {
    iii: Arc<IIIClient>,
    known: StdMutex<HashMap<String, (Chat, Instant)>>,
}

impl Chats {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self {
            iii,
            known: StdMutex::default(),
        }
    }

    fn known(&self) -> MutexGuard<'_, HashMap<String, (Chat, Instant)>> {
        self.known.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The chat of `session`, [`Chat::unknown`] when it can't be looked up.
    pub async fn of(&self, session: String) -> Chat {
        let before = self.known().get(&session).cloned();
        if let Some((chat, since)) = &before {
            let good_for = if chat.certain { KNOWN_FOR } else { FAILED_FOR };
            if since.elapsed() < good_for {
                return chat.clone();
            }
        }
        let lookup = |id: String| async move {
            let request = CallRequest {
                function_id: "session::get".to_string(),
                payload: json!({ "session_id": id }),
                action: None,
                timeout_ms: Some(LOOKUP_WITHIN.as_millis() as u64),
            };
            let answer = self.iii.call(request).await;
            answer
                .inspect_err(|error| tracing::warn!(%error, "session::get failed"))
                .ok()
        };
        let found = tokio::time::timeout(LOOKUP_WITHIN, top_of(&session, lookup)).await;
        let chat = found.ok().flatten().unwrap_or_else(|| {
            tracing::warn!(session, "can't tell which chat an agent's call comes from");
            // Its name may be another one by now; the chat it is part of isn't.
            match before {
                Some((chat, _)) if chat.certain => chat,
                _ => Chat::unknown(session.clone()),
            }
        });
        let mut known = self.known();
        if known.len() >= REMEMBERED {
            known.clear();
        }
        known.insert(session, (chat.clone(), Instant::now()));
        chat
    }
}

/// Walk up from `session` to the chat a person has on screen.
async fn top_of<F, Fut>(session: &str, lookup: F) -> Option<Chat>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Option<Value>>,
{
    let mut id = session.to_string();
    for _ in 0..MAX_PARENTS {
        // An unknown session answers null.
        let answer = lookup(id.clone()).await.filter(|a| !a.is_null())?;
        let text = |path: &str| {
            let text = answer.pointer(path).and_then(Value::as_str)?.trim();
            (!text.is_empty()).then(|| text.to_string())
        };
        let parent = text("/meta/metadata/parent_session_id")
            .or_else(|| text("/meta/metadata/side_chat_of"));
        match parent {
            Some(parent) => id = parent,
            None => {
                // A name goes into another agent's answer: one short line.
                let name = text("/meta/title").map(|t| {
                    let line = t.split_whitespace().collect::<Vec<_>>().join(" ");
                    line.chars().take(80).collect()
                });
                return Some(Chat {
                    id,
                    name,
                    certain: true,
                });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn top(session: &str) -> Option<Chat> {
        top_of(session, |id| async move {
            let (title, metadata) = match id.as_str() {
                "chat" => (" Fix\nthe  login ", json!({})),
                "side" => ("Side", json!({ "side_chat_of": "chat" })),
                "agent" => ("Agent", json!({ "parent_session_id": "side" })),
                "unnamed" => ("", json!({ "parent_session_id": "" })),
                "loop" => ("Loop", json!({ "parent_session_id": "loop" })),
                "slow" => return None,
                _ => return Some(Value::Null),
            };
            Some(json!({ "meta": { "title": title, "metadata": metadata } }))
        })
        .await
    }

    /// Nothing answers `session::get` here.
    #[tokio::test(start_paused = true)]
    async fn a_chat_once_known_stays_known_when_a_later_lookup_fails() {
        let iii = iii_sdk::register_worker("ws://127.0.0.1:9", iii_sdk::InitOptions::default());
        let chats = Chats::new(Arc::new(iii));
        assert!(!chats.of("agent".into()).await.certain);
        let chat = top("agent").await.unwrap();
        let since = Instant::now();
        chats.known().insert("agent".into(), (chat.clone(), since));
        tokio::time::advance(KNOWN_FOR).await;
        assert_eq!(chats.of("agent".into()).await, chat);
    }

    #[tokio::test]
    async fn a_sub_agent_counts_as_the_chat_on_screen() {
        for session in ["chat", "side", "agent"] {
            let chat = top(session).await.unwrap();
            assert_eq!(chat.id, "chat", "{session}");
            assert_eq!(chat.called(), "the chat 'Fix the login'");
        }
        assert_eq!(top("unnamed").await.unwrap().called(), "another chat");
        for session in ["gone", "loop", "slow"] {
            assert_eq!(top(session).await, None, "{session}");
        }
    }
}
