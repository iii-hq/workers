//! One observer per event for the worker. Runs listen for their own chat.
//! A model can be shared across chats, so all schedules waiting for a model
//! hear of a change. Each asks the harness what it means for its own run.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::FunctionRef;
use iii_sdk::{Capture, IIIClient, Observed, ObserverHandle, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};
use tokio::time::Instant;

pub(crate) const FIRST_LOOK: Duration = Duration::from_secs(5);
const LONGEST: Duration = Duration::from_secs(60);
const TARGET: &str = "cron::on-chat-changed";
pub(crate) const TURN_COMPLETED: &str = "harness::on-turn-completed";
const EVENTS: [&str; 5] = [
    "harness::on-turn-started",
    TURN_COMPLETED,
    "harness::on-observers-changed",
    "harness::on-ask-settled",
    "session::on-deleted",
];

/// Not `harness::accounts::on-changed`: while somebody observes it, tmux asks
/// its accounts every second.
const MODEL_EVENTS: [&str; 2] = [
    "router::provider::on-changed",
    "harness::usage-limits::on-changed",
];

#[derive(Deserialize, JsonSchema)]
struct Chat {
    session_id: String,
}

struct Listener {
    turn_end_only: bool,
    changed: Notify,
}

type Listeners = HashMap<String, Vec<Arc<Listener>>>;

#[derive(Clone, Default)]
pub struct ChatChanges {
    listeners: Arc<Mutex<Listeners>>,
    models: watch::Sender<()>,
}

impl ChatChanges {
    pub(crate) fn register(&self, iii: &IIIClient) -> (FunctionRef, Vec<ObserverHandle>) {
        let changes = self.clone();
        let target = iii.register_function(
            TARGET,
            RegisterFunction::new(move |event: Observed<Value, Chat>| {
                if MODEL_EVENTS.contains(&event.function_id.as_str()) {
                    changes.model_changed();
                } else if let Some(chat) = event.output {
                    changes.signal(&chat.session_id, &event.function_id);
                }
                Ok::<_, Error>(())
            })
            .description("Internal: asks schedules waiting on a chat or model to check again.")
            .metadata(json!({ "internal": true })),
        );
        let chats = EVENTS.map(|id| Source::function(id).capture([Capture::Output]));
        // The model can be shared across chats. No event payload is needed.
        let models = MODEL_EVENTS.map(|id| Source::function(id).capture([]));
        let observers = chats
            .into_iter()
            .chain(models)
            .map(|source| iii.observe(source, TARGET))
            .collect();
        (target, observers)
    }

    pub(crate) fn model_changed(&self) {
        self.models.send_replace(());
    }

    pub(crate) fn models(&self) -> watch::Receiver<()> {
        self.models.subscribe()
    }

    fn listeners(&self) -> MutexGuard<'_, Listeners> {
        self.listeners.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn signal(&self, session_id: &str, source: &str) {
        if let Some(waiting) = self.listeners().get(session_id) {
            for listener in waiting {
                if !listener.turn_end_only || source == TURN_COMPLETED {
                    listener.changed.notify_one();
                }
            }
        }
    }

    /// Subscribe before asking. A change during the call stays unread until
    /// the next wait, and a hundred such changes still mean one more look.
    pub(crate) fn listen(&self, session_id: &str) -> ChatWait {
        self.subscribe(session_id, false)
    }

    pub(crate) fn listen_for_turn_end(&self, session_id: &str) -> ChatWait {
        self.subscribe(session_id, true)
    }

    fn subscribe(&self, session_id: &str, turn_end_only: bool) -> ChatWait {
        let changes = Arc::new(Listener {
            turn_end_only,
            changed: Notify::new(),
        });
        self.listeners()
            .entry(session_id.to_owned())
            .or_default()
            .push(changes.clone());
        ChatWait {
            chats: self.clone(),
            session_id: session_id.to_owned(),
            changes,
            delay: FIRST_LOOK,
            at_least: false,
        }
    }
}

pub(crate) struct ChatWait {
    chats: ChatChanges,
    pub(crate) session_id: String,
    changes: Arc<Listener>,
    delay: Duration,
    /// The next wait lasts its time, whatever is heard meanwhile.
    at_least: bool,
}

impl Drop for ChatWait {
    fn drop(&mut self) {
        let mut listeners = self.chats.listeners();
        let Some(waiting) = listeners.get_mut(&self.session_id) else {
            return;
        };
        waiting.retain(|changes| !Arc::ptr_eq(changes, &self.changes));
        if waiting.is_empty() {
            listeners.remove(&self.session_id);
        }
    }
}

impl ChatWait {
    pub(crate) fn next_in(&mut self, delay: Duration) {
        self.delay = delay;
    }

    /// For a second look that is there to see what begins after the first: an
    /// event right behind it must not bring the two together.
    pub(crate) fn not_before(&mut self, delay: Duration) {
        self.delay = delay;
        self.at_least = true;
    }

    /// A lost event or an older harness can cost at most a minute. Leave
    /// time for the answer even on a short run. A carried turn has no deadline.
    pub(crate) async fn wait(&mut self, deadline: Option<Instant>) {
        let mut wait = self.delay;
        if let Some(up) = deadline {
            let left = up.duration_since(Instant::now());
            wait = wait
                .min((left / 2).max(Duration::from_millis(250)))
                .min(left);
        }
        if std::mem::take(&mut self.at_least) {
            // What is heard meanwhile leads to one more look after this one.
            tokio::time::sleep(wait).await;
            self.delay = FIRST_LOOK;
            return;
        }
        self.delay = if tokio::time::timeout(wait, self.changes.changed.notified())
            .await
            .is_ok()
        {
            FIRST_LOOK
        } else {
            (self.delay * 2).clamp(FIRST_LOOK, LONGEST)
        };
    }
}
