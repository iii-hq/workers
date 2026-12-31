//! The other workers on the engine of this machine: which of them are there, and how they are asked.
//!
//! Any of them may be missing, old or slow, and the chat goes on without it. So what is there is looked up, every
//! question has a time limit, and what goes wrong is told in words that a person can do something with.

use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use iii_chat_protocol::entry::line;
use iii_chat_protocol::{ChatError, Res};
use iii_sdk::errors::Error;
use iii_sdk::{RegisterFunction, Source};
use serde_json::{Value, json};

use crate::chat::Chat;
use crate::events::ChatEvent;
use crate::functions::{Done, Empty};
use crate::link::ask;

const CHANGED: &str = "engine::on-functions-changed";
const ON_CHANGE: &str = "chat-client::on-functions-change";
/// A worker that starts tells the engine of its functions one after the other.
const SETTLES: Duration = Duration::from_millis(300);
const LOOK_MS: u64 = 5_000;

/// How the functions begin that something here asks for.
const PREFIXES: [&str; 7] = [
    "kanban::",
    "github::",
    "storage::",
    "database::",
    "voice::dictation::",
    "harness::",
    "directory::agents::",
];

/// The functions of other workers, as they were when they last changed.
#[derive(Default)]
pub struct Others(RwLock<BTreeSet<String>>);

impl Others {
    pub fn has(&self, id: &str) -> bool {
        let there = self.0.read().unwrap_or_else(|p| p.into_inner());
        there.contains(id)
    }

    pub fn has_all(&self, ids: &[&str]) -> bool {
        ids.iter().all(|id| self.has(id))
    }

    /// Whether a worker is there at all, however old.
    pub fn has_any(&self, prefix: &str) -> bool {
        let there = self.0.read().unwrap_or_else(|p| p.into_inner());
        there.iter().any(|id| id.starts_with(prefix))
    }
}

fn listed(answer: &Value) -> impl Iterator<Item = String> + '_ {
    let rows = answer["functions"].as_array().into_iter().flatten();
    rows.filter_map(|row| row["function_id"].as_str().map(str::to_owned))
}

/// Some workers write a JSON object with a `code` and a `message` as the message of an error. The SDK puts words of its
/// own before it: `handler error: {…}`.
pub(crate) fn inside(message: &str) -> Value {
    let object = message.find('{').zip(message.rfind('}'));
    object
        .and_then(|(from, to)| message.get(from..=to))
        .and_then(|object| serde_json::from_str(object).ok())
        .unwrap_or(Value::Null)
}

/// What another worker said went wrong.
pub(crate) fn problem(worker: &str, error: Error) -> ChatError {
    let Error::Remote { code, message, .. } = error else {
        return ChatError::new("NO_ANSWER", format!("{worker} did not answer."));
    };
    let is = |known: &str| code.eq_ignore_ascii_case(known);
    if is("function_not_found") {
        return ChatError::new(
            "NOT_HERE",
            format!("{worker} is not running on this machine, or it is too old for this."),
        );
    }
    if is("timeout") || is("invocation_stopped") {
        return ChatError::new("NO_ANSWER", format!("{worker} did not answer in time."));
    }
    let inside = inside(&message);
    let text = |field: &str| inside[field].as_str().map(str::to_owned);
    let said = text("message")
        .or_else(|| text("error"))
        .unwrap_or_else(|| {
            let bare = message.strip_prefix("handler error: ");
            bare.unwrap_or(&message).to_owned()
        });
    ChatError::new(
        text("code").unwrap_or(code),
        format!("{worker}: {}", line(&said, 300)),
    )
}

impl Chat {
    /// Asks another worker. `worker` is its name for a person.
    pub async fn other(&self, worker: &str, id: &str, payload: Value, ms: u64) -> Res<Value> {
        let answer = ask(&self.iii, id, payload, ms).await;
        answer.map_err(|error| problem(worker, error))
    }

    /// Looks which functions of the others are there. True when it is not as before.
    async fn look_around(&self) -> bool {
        let asked = PREFIXES.map(|prefix| {
            let payload = json!({ "prefix": prefix, "include_internal": true });
            ask(&self.iii, "engine::functions::list", payload, LOOK_MS)
        });
        let mut there = BTreeSet::new();
        for answer in futures_util::future::join_all(asked).await {
            // An engine that is away for a moment has not lost its workers.
            let Ok(answer) = answer else { return false };
            there.extend(listed(&answer));
        }
        let mut known = self.others.0.write().unwrap_or_else(|p| p.into_inner());
        let changed = *known != there;
        *known = there;
        changed
    }

    /// Looks again, and tells the pages when something else can be done here now.
    pub(crate) async fn look_and_tell(&self) {
        let before = self.status().can;
        if self.look_around().await {
            let status = self.status();
            if status.can != before {
                let status = Box::new(status);
                self.emit(ChatEvent::Status { status }).await;
            }
        }
    }
}

/// Keeps what is known of the other workers as it is.
pub fn follow(chat: &Arc<Chat>) {
    let changed = Arc::new(tokio::sync::Notify::new());
    let tell = changed.clone();
    chat.iii.register_function(
        ON_CHANGE,
        RegisterFunction::new(move |_: Empty| {
            tell.notify_one();
            Ok::<_, Error>(Done { ok: true })
        })
        .description("Internal: a worker came or went on this engine.")
        .metadata(json!({ "internal": true }))
        .observable(false),
    );
    let observer = chat.iii.observe(Source::function(CHANGED), ON_CHANGE);
    let chat = Arc::downgrade(chat);
    tokio::spawn(async move {
        // What changes before that is seen by the first look, which comes even when the engine tells of no changes.
        let _ = tokio::time::timeout(Duration::from_millis(LOOK_MS), observer.ready()).await;
        loop {
            let Some(chat) = chat.upgrade() else { return };
            chat.look_and_tell().await;
            drop(chat);
            changed.notified().await;
            tokio::time::sleep(SETTLES).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(code: &str, message: &str) -> Error {
        Error::Remote {
            code: code.into(),
            message: message.into(),
            stacktrace: None,
        }
    }

    #[test]
    fn a_problem_of_another_worker_is_told_in_words() {
        let error = problem("Kanban", remote("function_not_found", "x"));
        assert_eq!(error.code, "NOT_HERE");
        let error = problem("Kanban", remote("TIMEOUT", "x"));
        assert_eq!(error.message, "Kanban did not answer in time.");
        let error = problem("GitHub", remote("not_signed_in", "Run\ngh auth login."));
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            ("not_signed_in", "GitHub: Run gh auth login.")
        );
        // As voice and database write it.
        let inside = r#"{"code":"no_model","message":"No model is installed."}"#;
        let error = problem("Voice", remote("invocation_failed", inside));
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            ("no_model", "Voice: No model is installed.")
        );
        // The SDK of the worker puts words of its own before them.
        for (theirs, code, said) in [
            (inside, "no_model", "Voice: No model is installed."),
            ("It is {away}", "invocation_failed", "Voice: It is {away}"),
        ] {
            let theirs = Error::Handler(theirs.into()).to_string();
            assert!(theirs.starts_with("handler error: "));
            let error = problem("Voice", remote("invocation_failed", &theirs));
            assert_eq!((error.code.as_str(), error.message.as_str()), (code, said));
        }
    }

    #[test]
    fn the_functions_are_read_by_their_ids() {
        let answer = json!({ "functions": [{ "function_id": "kanban::board::get" }, { "id": 1 }] });
        assert_eq!(listed(&answer).collect::<Vec<_>>(), ["kanban::board::get"]);
        assert_eq!(listed(&json!({})).count(), 0);
    }
}
