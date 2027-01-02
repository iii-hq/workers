//! The session events this worker provides, as observable functions. Each
//! is private (only this worker calls it), and its handler returns the event
//! it is called with: that event is what observers observe. None takes
//! args; observers select a session with a filter on `input.session_id`.
//! Calls are fire-and-forget (`CallAction::Void`), iii delivers them, and an
//! event nobody observes is never built.

use std::sync::Arc;

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, ObserveRejection, Observer, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::driver::Screen;
use crate::frames::AGENTS_TARGET;
use crate::journal::{Act, Conversation};

pub const ON_SESSION_STARTED_FN: &str = "computer::on-session-started";
pub const ON_SESSION_STOPPED_FN: &str = "computer::on-session-stopped";
pub const ON_ACTIVITY_FN: &str = "computer::on-activity";
pub const ON_ACTED_FN: &str = "computer::on-acted";
pub const ON_SESSION_CHANGED_FN: &str = "computer::on-session-changed";
pub const ON_POINTER_FN: &str = "computer::on-pointer";
pub const ON_SNAPSHOT_FN: &str = "computer::on-snapshot";
pub const SESSION_STARTED_DESC: &str =
    "A desktop session connected and is ready to drive. No args; filter on input.session_id.";
pub const SESSION_STOPPED_DESC: &str =
    "A desktop session ended (stopped or idle). No args; filter on input.session_id.";
pub const ACTIVITY_DESC: &str = "A caller drove a desktop session (computer::act or computer::run); the console's live \
     preview shows that session. No args; filter on input.session_id.";
pub const ACTED_DESC: &str = "An action was made on a computer: which, where, for which conversation, and whether the \
     screen changed. Of what is typed it tells how many characters, never which. Told twice with \
     the same id: as the action lands, and once the screen settled (settled: true, with \
     changed). No args; filter on input.session_id. This is what to observe instead of \
     computer::act, which cannot be observed.";
pub const SESSION_CHANGED_DESC: &str = "Something about a computer changed that computer::sessions::list tells: `what` is `hold` \
     (a person took the wheel, or gave it back), `run` (a computer::run began, asks for a text, \
     or ended), `name` or `screen` (its size). No args; filter on input.session_id.";
pub const POINTER_DESC: &str = "A person who uses the live picture as a trackpad moved the pointer: where it is now, up to 30 \
     times a second. For the app that draws it; an agent's observer is refused. No args; filter \
     on input.session_id.";
pub const SNAPSHOT_DESC: &str = "A person took a SnapShot of a window: its id, for the console page that puts it into the draft \
     of a chat. An agent's observer is refused. No args; it belongs to no session, so there is \
     nothing to filter on.";
const SNAPSHOTS_NOT_FOR_AGENTS: &str = "a SnapShot is the person's own until they send it; an agent \
     gets it with their message";
const NOT_FOR_AGENTS: &str = "the pointer is for the app that draws it while a person moves it; \
     observe computer::on-acted";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    SessionStarted,
    SessionStopped,
    Activity,
    Acted,
    SessionChanged,
    Pointer,
    SnapShot,
}

impl EventKind {
    pub fn function_id(&self) -> &'static str {
        match self {
            EventKind::SessionStarted => ON_SESSION_STARTED_FN,
            EventKind::SessionStopped => ON_SESSION_STOPPED_FN,
            EventKind::Activity => ON_ACTIVITY_FN,
            EventKind::Acted => ON_ACTED_FN,
            EventKind::SessionChanged => ON_SESSION_CHANGED_FN,
            EventKind::Pointer => ON_POINTER_FN,
            EventKind::SnapShot => ON_SNAPSHOT_FN,
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            EventKind::SessionStarted => SESSION_STARTED_DESC,
            EventKind::SessionStopped => SESSION_STOPPED_DESC,
            EventKind::Activity => ACTIVITY_DESC,
            EventKind::Acted => ACTED_DESC,
            EventKind::SessionChanged => SESSION_CHANGED_DESC,
            EventKind::Pointer => POINTER_DESC,
            EventKind::SnapShot => SNAPSHOT_DESC,
        }
    }

    pub fn all() -> [EventKind; 7] {
        [
            EventKind::SessionStarted,
            EventKind::SessionStopped,
            EventKind::Activity,
            EventKind::Acted,
            EventKind::SessionChanged,
            EventKind::Pointer,
            EventKind::SnapShot,
        ]
    }
}

// ---------------------------------------------------------------------------
// Events (what the functions return, and observers observe)
// ---------------------------------------------------------------------------

/// What `computer::on-session-started` returns: a desktop session is
/// connected and ready.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionStartedEvent {
    pub session_id: String,
    /// The endpoint the session is driving (`native` for the local machine).
    pub endpoint: String,
    /// Informational guest OS label (`linux`, `macos`, ...).
    pub os: String,
    pub screen: Screen,
    pub timestamp: i64,
}

/// What `computer::on-activity` returns: a caller drove a session. Called
/// when a `computer::act` call reaches it, or a `computer::run` passed its
/// checks and holds it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ActivityEvent {
    pub session_id: String,
    /// The function called: `computer::act` or `computer::run`.
    pub function: String,
    /// For whom: left out when no conversation made the call (a person, a script).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<Conversation>,
    pub timestamp: i64,
}

/// What `computer::on-session-stopped` returns: a session ended; see
/// `reason`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionStoppedEvent {
    pub session_id: String,
    /// One of `stopped`, `idle`.
    pub reason: String,
    pub timestamp: i64,
}

/// What changed about a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// A person took the wheel, or gave it back.
    Hold,
    /// A run began, asks for a text, or ended.
    Run,
    Name,
    /// The screen has another size.
    Screen,
}

/// What `computer::on-session-changed` returns: read
/// `computer::sessions::list` again.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionChangedEvent {
    pub session_id: String,
    pub what: What,
    pub timestamp: i64,
}

/// What `computer::on-pointer` returns: the pixel it is on, of a screen of
/// that size.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PointerEvent {
    pub session_id: String,
    pub x: i64,
    pub y: i64,
    pub width: u32,
    pub height: u32,
    /// How often it was moved: the greater one is the newer place.
    pub moves: u64,
    pub timestamp: i64,
}

/// What `computer::on-snapshot` returns. Neither the picture nor the window's
/// title: traces and observers get none of it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SnapShotEvent {
    /// The SnapShot's `id`: it is told once, and keeps this when it is delivered
    /// again.
    pub event_id: String,
    pub id: String,
    pub timestamp: i64,
}

// ---------------------------------------------------------------------------
// Registration
// ---------------------------------------------------------------------------

/// Register the event functions. Runs before `functions::register_all`
/// so every emit has its function.
pub fn register(iii: &IIIClient) {
    iii.register_function(
        ON_SESSION_STARTED_FN,
        RegisterFunction::new(|event: SessionStartedEvent| Ok::<_, Error>(event))
            .description(SESSION_STARTED_DESC)
            .private(),
    );
    iii.register_function(
        ON_SESSION_STOPPED_FN,
        RegisterFunction::new(|event: SessionStoppedEvent| Ok::<_, Error>(event))
            .description(SESSION_STOPPED_DESC)
            .private(),
    );
    iii.register_function(
        ON_ACTIVITY_FN,
        RegisterFunction::new(|event: ActivityEvent| Ok::<_, Error>(event))
            .description(ACTIVITY_DESC)
            .private(),
    );
    iii.register_function(
        ON_ACTED_FN,
        RegisterFunction::new(|event: Act| Ok::<_, Error>(event))
            .description(ACTED_DESC)
            .private(),
    );
    iii.register_function(
        ON_SESSION_CHANGED_FN,
        RegisterFunction::new(|event: SessionChangedEvent| Ok::<_, Error>(event))
            .description(SESSION_CHANGED_DESC)
            .private(),
    );
    // Before they are registered, so that the hook sees every observer.
    for (function_id, why) in [
        (ON_POINTER_FN, NOT_FOR_AGENTS),
        (ON_SNAPSHOT_FN, SNAPSHOTS_NOT_FOR_AGENTS),
    ] {
        iii.on_observer_added_for(function_id, move |observer: Observer| async move {
            if observer.target() == AGENTS_TARGET {
                return Err(ObserveRejection::new("NOT_FOR_AGENTS", why));
            }
            Ok(())
        });
    }
    iii.register_function(
        ON_POINTER_FN,
        RegisterFunction::new(|event: PointerEvent| Ok::<_, Error>(event))
            .description(POINTER_DESC)
            .private(),
    );
    iii.register_function(
        ON_SNAPSHOT_FN,
        RegisterFunction::new(|event: SnapShotEvent| Ok::<_, Error>(event))
            .description(SNAPSHOT_DESC)
            .private(),
    );
    for kind in EventKind::all() {
        tracing::info!(
            function_id = kind.function_id(),
            "registered event function"
        );
    }
}

// ---------------------------------------------------------------------------
// Emission
// ---------------------------------------------------------------------------

/// Where an event goes. Production calls the function on the bus; tests
/// record.
#[async_trait]
pub trait EventSink: Send + Sync {
    /// Whether anything observes `function_id`.
    fn observed(&self, function_id: &str) -> bool;
    async fn call(&self, function_id: &str, payload: Value);
}

/// A fire-and-forget call of the event function, so the caller that
/// produced the event is never blocked on observers. Failures are logged
/// and swallowed.
pub struct IiiEventSink {
    iii: Arc<IIIClient>,
}

impl IiiEventSink {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self { iii }
    }
}

#[async_trait]
impl EventSink for IiiEventSink {
    fn observed(&self, function_id: &str) -> bool {
        self.iii.is_observed(function_id)
    }

    async fn call(&self, function_id: &str, payload: Value) {
        let request = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        if let Err(e) = self.iii.call(request).await {
            tracing::warn!(function_id, error = %e, "event call failed");
        }
    }
}

/// Builds and sends each event, only while its function is observed.
pub struct Emitter {
    sink: Arc<dyn EventSink>,
}

impl Emitter {
    pub fn new(sink: Arc<dyn EventSink>) -> Self {
        Self { sink }
    }

    /// Tells nobody: tests.
    #[cfg(test)]
    pub(crate) fn silent() -> Self {
        struct Nobody;
        #[async_trait]
        impl EventSink for Nobody {
            fn observed(&self, _: &str) -> bool {
                false
            }
            async fn call(&self, _: &str, _: Value) {}
        }
        Self::new(Arc::new(Nobody))
    }

    pub async fn emit<T: Serialize>(&self, kind: EventKind, event: &T) {
        let function_id = kind.function_id();
        if !self.sink.observed(function_id) {
            return;
        }
        let payload = match serde_json::to_value(event) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(error = %e, "event failed to serialize");
                return;
            }
        };
        self.sink.call(function_id, payload).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Records calls; observes only the function ids it was given.
    struct Recorder {
        observed: Vec<&'static str>,
        calls: Mutex<Vec<(String, Value)>>,
    }

    #[async_trait]
    impl EventSink for Recorder {
        fn observed(&self, function_id: &str) -> bool {
            self.observed.contains(&function_id)
        }

        async fn call(&self, function_id: &str, payload: Value) {
            self.calls
                .lock()
                .unwrap()
                .push((function_id.to_string(), payload));
        }
    }

    fn stopped(session_id: &str) -> SessionStoppedEvent {
        SessionStoppedEvent {
            session_id: session_id.to_string(),
            reason: "stopped".to_string(),
            timestamp: 0,
        }
    }

    #[test]
    fn every_kind_names_its_function() {
        let ids: Vec<&str> = EventKind::all()
            .iter()
            .map(EventKind::function_id)
            .collect();
        assert_eq!(
            ids,
            vec![
                ON_SESSION_STARTED_FN,
                ON_SESSION_STOPPED_FN,
                ON_ACTIVITY_FN,
                ON_ACTED_FN,
                ON_SESSION_CHANGED_FN,
                ON_POINTER_FN,
                ON_SNAPSHOT_FN,
            ]
        );
        for kind in EventKind::all() {
            assert!(kind.function_id().starts_with("computer::on-"));
            assert_eq!(
                kind.description().contains("input.session_id"),
                kind != EventKind::SnapShot
            );
        }
    }

    #[tokio::test]
    async fn emit_calls_the_function_only_while_it_is_observed() {
        let recorder = Arc::new(Recorder {
            observed: vec![ON_SESSION_STOPPED_FN],
            calls: Mutex::new(Vec::new()),
        });
        let emitter = Emitter::new(recorder.clone());
        emitter
            .emit(EventKind::SessionStopped, &stopped("c1"))
            .await;
        emitter
            .emit(
                EventKind::Activity,
                &ActivityEvent {
                    session_id: "c1".to_string(),
                    function: "computer::act".to_string(),
                    conversation: None,
                    timestamp: 0,
                },
            )
            .await;

        let calls = recorder.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 1, "computer::on-activity is not observed");
        let (function_id, payload) = &calls[0];
        assert_eq!(function_id, ON_SESSION_STOPPED_FN);
        assert_eq!(payload["session_id"], "c1");
        assert_eq!(payload["reason"], "stopped");
    }
}
