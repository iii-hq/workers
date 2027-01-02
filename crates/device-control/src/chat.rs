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
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Chat {
    pub id: String,
    /// What the person calls it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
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

/// The chats on whose screen something an agent does belongs: its own, and the
/// one it was started from. None when it isn't known which chat it is: then it is
/// everybody's.
pub fn shown_in(session: Option<String>, chat: Option<&Chat>) -> Vec<String> {
    let Some(chat) = chat.filter(|chat| chat.certain) else {
        return Vec::new();
    };
    let own = session.filter(|id| *id != chat.id);
    own.into_iter().chain([chat.id.clone()]).collect()
}

/// Workers that call whatever function somebody else names, in their own name:
/// their call says nothing of who asked. `*` ends a name that goes on. The same
/// as in `iii-cloud/src/power.rs`, which says of each why.
const RELAYS: [&str; 12] = [
    "queue",
    "iii-queue",
    "sandbox-code-runner*",
    "code-runner",
    "fp",
    "harness",
    "mcp-server",
    "bridge",
    "mesh*",
    "http",
    "workflow",
    "cron",
];

/// Whether a part of a worker's name is `pattern`: a name may say through what
/// it came (`rbac-proxy:<session>:<name>`).
fn is_named(worker: &str, pattern: &str) -> bool {
    worker
        .split(':')
        .any(|part| match pattern.strip_suffix('*') {
            Some(start) => part.starts_with(start),
            None => part == pattern,
        })
}

/// Whether what [`calling_session`] told is no session, but a worker that calls
/// for others or an observer.
pub fn is_for_others(session: &str) -> bool {
    session == OBSERVER || RELAYS.iter().any(|relay| is_named(session, relay))
}

const OBSERVER: &str = "an observer";

/// The session that makes this call: the harness names it on the call itself,
/// or in the baggage of its turn. A call by a worker that calls for others, or
/// through an observer, is taken for a session of that name: whoever asked can
/// be an agent, so it is never a person's. Read it in the handler's own task,
/// before anything is awaited.
pub fn calling_session() -> Option<String> {
    use opentelemetry::baggage::BaggageExt;
    let call = iii_sdk::current_invocation();
    let call = call.as_ref();
    let context = opentelemetry::Context::current();
    let turn = context
        .baggage()
        .get("iii.session.id")
        .map(|id| id.as_ref());
    session_of(
        call.and_then(|call| call.metadata.as_ref()?.get("__harness_session")?.as_str()),
        turn,
        call.and_then(|call| call.caller.as_ref()?.worker_name.as_deref()),
        call.is_some_and(|call| call.activation.is_some()),
    )
}

fn session_of(
    marked: Option<&str>,
    turn: Option<&str>,
    worker: Option<&str>,
    observed: bool,
) -> Option<String> {
    let named = |id: &str| Some(id.trim().to_string()).filter(|id| !id.is_empty());
    let worker = worker.unwrap_or_default();
    // The code in it connects by itself and could write the mark.
    if is_named(worker, "sandbox-code-runner*") {
        return named(worker);
    }
    (marked.and_then(named))
        .or_else(|| turn.and_then(named))
        .or_else(|| is_for_others(worker).then(|| worker.to_string()))
        .or_else(|| observed.then(|| OBSERVER.to_string()))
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

    #[test]
    fn who_calls_for_others_is_no_person() {
        let by = |worker| session_of(None, None, Some(worker), false);
        for worker in [
            "code-runner",
            "sandbox-code-runner:run",
            "mcp-server",
            "queue",
            "mesh-node-2",
            "rbac-proxy:laptop::bridge",
        ] {
            assert_eq!(by(worker).as_deref(), Some(worker));
        }
        for worker in ["browser:0a1b2c3d", "ade", "host:4711", "my-queue", ""] {
            assert_eq!(by(worker), None, "{worker}");
        }
        assert!(session_of(None, None, Some("iii-engine"), true).is_some());
        assert_eq!(session_of(None, None, None, false), None);
        // What the harness says counts more, but not from a sandbox's own code.
        let marked = |worker| session_of(Some("s1"), None, Some(worker), false).unwrap();
        assert_eq!(marked("harness"), "s1");
        assert_eq!(marked("sandbox-code-runner"), "sandbox-code-runner");
        let turn = session_of(None, Some("s1"), Some("code-runner"), false);
        assert_eq!(turn.unwrap(), "s1");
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

    #[test]
    fn a_helper_is_shown_in_its_own_chat_and_in_the_one_that_started_it() {
        let chat = |id: &str| Chat {
            id: id.into(),
            name: None,
            certain: true,
        };
        let (root, helper) = (chat("root"), || Some("helper".to_string()));
        assert_eq!(shown_in(helper(), Some(&root)), ["helper", "root"]);
        assert_eq!(shown_in(Some("root".into()), Some(&root)), ["root"]);
        assert_eq!(shown_in(None, Some(&root)), ["root"]);
        // A person, a script, or a session nobody could look up.
        assert!(shown_in(None, None).is_empty());
        assert!(shown_in(helper(), Some(&Chat::unknown("helper".into()))).is_empty());
    }
}
