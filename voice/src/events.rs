//! The event functions this worker provides, and the emitter that calls them.
//!
//! Each event is a private function whose handler returns the event it is
//! called with. The worker calls the function when the event happens,
//! fire-and-forget (`CallAction::Void`), and only while something observes it
//! (one atomic load); every observer whose filters match receives the call.
//! The functions take no args: consumers select events with filters on the
//! event's fields, `input.session_id` for dictation events.

use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::call::CallEvent;
use crate::hotkey::HotkeyEvent;
use crate::models::Progress;
use crate::problem::{Problem, Side};

pub const ON_TRANSCRIPT_FN: &str = "voice::on-transcript";
pub const ON_SESSION_STARTED_FN: &str = "voice::on-session-started";
pub const ON_SESSION_STOPPED_FN: &str = "voice::on-session-stopped";
pub const ON_CALL_FN: &str = "voice::on-call";
pub const ON_MODEL_PROGRESS_FN: &str = "voice::on-model-progress";
pub const ON_HOTKEY_FN: &str = "voice::on-hotkey";
pub const ON_SETTINGS_CHANGED_FN: &str = "voice::on-settings-changed";
pub const ON_CHOICE_FN: &str = "voice::on-choice";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    Transcript,
    SessionStarted,
    SessionStopped,
    Call,
    ModelProgress,
    Hotkey,
    SettingsChanged,
    Choice,
}

impl EventKind {
    /// The function observers observe for this event.
    pub fn function_id(&self) -> &'static str {
        match self {
            EventKind::Transcript => ON_TRANSCRIPT_FN,
            EventKind::SessionStarted => ON_SESSION_STARTED_FN,
            EventKind::SessionStopped => ON_SESSION_STOPPED_FN,
            EventKind::Call => ON_CALL_FN,
            EventKind::ModelProgress => ON_MODEL_PROGRESS_FN,
            EventKind::Hotkey => ON_HOTKEY_FN,
            EventKind::SettingsChanged => ON_SETTINGS_CHANGED_FN,
            EventKind::Choice => ON_CHOICE_FN,
        }
    }

    pub fn all() -> [EventKind; 8] {
        [
            EventKind::Transcript,
            EventKind::SessionStarted,
            EventKind::SessionStopped,
            EventKind::Call,
            EventKind::ModelProgress,
            EventKind::Hotkey,
            EventKind::SettingsChanged,
            EventKind::Choice,
        ]
    }
}

/// What a transcript event says about the session's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptKind {
    /// Replaces the in-progress text of the current segment.
    Partial,
    /// Commits a segment; the in-progress text is empty again.
    Final,
    /// The session ended; no more events follow.
    Closed,
    /// Something went wrong; see `reason`. The session may keep running.
    Error,
}

/// `voice::on-transcript` — one step of a dictation session's text.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptEvent {
    pub session_id: String,
    /// Monotonic per session; a receiver drops anything not newer than what
    /// it has seen.
    pub seq: u64,
    pub kind: TranscriptKind,
    pub text: String,
    /// Index of the segment this event belongs to.
    pub segment: u32,
    pub timestamp_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What a person can do about it: with an `error`, or with a `final` whose
    /// live words had to stand for those of a service that failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
    /// When the words of a `final` began to be said, for the calls of this
    /// worker: they are written a while later.
    #[serde(skip)]
    pub began: Option<Instant>,
}

/// `voice::on-session-started` — a dictation session is ready for audio.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionStartedEvent {
    pub session_id: String,
    pub model: String,
    pub timestamp_ms: i64,
}

/// `voice::on-session-stopped` — a session ended; see `reason`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionStoppedEvent {
    pub session_id: String,
    /// One of `stopped`, `discarded`, `idle`, `shutdown`.
    pub reason: String,
    pub timestamp_ms: i64,
}

/// `voice::on-settings-changed` — the speech settings record changed; a
/// client holding a copy reads it again with `voice::settings::get`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SettingsChangedEvent {
    /// The record's version after the change.
    pub version: u64,
    pub timestamp_ms: i64,
}

/// What became of a choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceState {
    /// Its download is on the way.
    Getting,
    /// It is the one in use now.
    Chosen,
    /// It did not come; the one before goes on.
    Failed,
    /// Somebody stopped its download.
    Cancelled,
    /// What there is to choose changed: a provider came, went, or got its key.
    Options,
}

/// `voice::on-choice` — who listens or reads aloud changed, or is about to.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChoiceEvent {
    #[serde(default, rename = "for", skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    /// The option, as `voice::choices::list` names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
    pub state: ChoiceState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub received_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
    pub timestamp_ms: i64,
}

/// Register the event functions. Each is private (only this worker calls it;
/// anyone may observe it) and its handler returns the event, so observers
/// observe the event itself.
pub fn register(iii: &IIIClient) {
    register_source::<TranscriptEvent>(
        iii,
        ON_TRANSCRIPT_FN,
        "A dictation wrote words or ended",
        "A dictation session produced text: a partial replaces the in-progress text, a \
         final commits a segment, closed ends the session. Observe it with a filter on \
         input.session_id to follow one session.",
    );
    register_source::<SessionStartedEvent>(
        iii,
        ON_SESSION_STARTED_FN,
        "A dictation started",
        "A dictation session is ready for audio. Filter on input.session_id.",
    );
    register_source::<SessionStoppedEvent>(
        iii,
        ON_SESSION_STOPPED_FN,
        "A dictation ended",
        "A dictation session ended (stopped, discarded, idle, or worker shutdown). Filter \
         on input.session_id.",
    );
    register_source::<CallEvent>(
        iii,
        ON_CALL_FN,
        "Something happened in a call",
        "One step of a call, the live side chat of the Chat spoken: who has the floor, the \
         words of the person, a sentence of the agent (its sound goes only to the caller's own \
         function), a tool, something that waits for a tap, and the end with its reason and \
         turns. Filter on input.session_id (the side chat) or input.call_id.",
    );
    register_source::<Progress>(
        iii,
        ON_MODEL_PROGRESS_FN,
        "A model's download moved on or ended",
        "Bytes received while a speech model downloads, one event per megabyte and a \
         final done event (with error when the download failed). Filter on input.id.",
    );
    register_source::<HotkeyEvent>(
        iii,
        ON_HOTKEY_FN,
        "The fn key was pressed or let go",
        "The fn (globe) key on macOS, which browsers never see: action down, up, or chord \
         when another key was pressed while it was held. The console dictates while it \
         is held. Needs Input Monitoring for the app running iii; see voice::doctor.",
    );
    register_source::<SettingsChangedEvent>(
        iii,
        ON_SETTINGS_CHANGED_FN,
        "Speech settings changed",
        "The speech settings record (presets, per-language voices and models, default \
         speed) changed, through voice::settings::set, voice::presets::*, or the voice \
         configuration. Carries the new version; read the record with voice::settings::get.",
    );
    register_source::<ChoiceEvent>(
        iii,
        ON_CHOICE_FN,
        "Who listens or reads aloud changed",
        "Who listens or reads aloud: getting while its download comes (at most once a second), \
         then chosen, failed (with problem) or cancelled; options when there is something else to \
         choose from. Filter on input.for, and read voice::choices::list again on anything but \
         getting.",
    );
}

fn register_source<E>(iii: &IIIClient, id: &str, title: &str, description: &str)
where
    E: Serialize + DeserializeOwned + JsonSchema + Send + 'static,
{
    iii.register_function(
        id,
        RegisterFunction::new(|event: E| Ok::<_, Error>(event))
            .description(description)
            .metadata(serde_json::json!({ "title": title }))
            .private(),
    );
    tracing::info!(function_id = id, "registered event function");
}

/// How an event reaches iii. Production calls over the bus; tests record.
#[async_trait]
pub trait EventDeliverer: Send + Sync {
    /// Whether anything observes `function_id`.
    fn is_observed(&self, function_id: &str) -> bool;

    /// Call `function_id` with `payload`, fire-and-forget.
    async fn call(&self, function_id: &str, payload: Value);
}

/// Fire-and-forget bus delivery so the caller that produced the event is never
/// blocked on observer latency. Failures are logged and swallowed.
pub struct IiiDeliverer {
    iii: Arc<IIIClient>,
}

impl IiiDeliverer {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self { iii }
    }
}

#[async_trait]
impl EventDeliverer for IiiDeliverer {
    fn is_observed(&self, function_id: &str) -> bool {
        self.iii.is_observed(function_id)
    }

    async fn call(&self, function_id: &str, payload: Value) {
        let iii = self.iii.clone();
        let function_id = function_id.to_string();
        tokio::spawn(async move {
            let res = iii
                .call(CallRequest {
                    function_id: function_id.clone(),
                    payload,
                    action: Some(CallAction::Void),
                    timeout_ms: None,
                })
                .await;
            if let Err(e) = res {
                tracing::debug!(function_id, error = %e, "event delivery failed");
            }
        });
    }
}

/// Calls the event functions, and a dictation session's own output function.
pub struct Emitter {
    deliverer: Arc<dyn EventDeliverer>,
}

impl Emitter {
    pub fn new(deliverer: Arc<dyn EventDeliverer>) -> Self {
        Self { deliverer }
    }

    /// Call the event's function when anything observes it.
    pub async fn emit<T: Serialize>(&self, kind: EventKind, event: &T) {
        let function_id = kind.function_id();
        if !self.deliverer.is_observed(function_id) {
            return;
        }
        let payload = match serde_json::to_value(event) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(error = %e, "event serialization failed");
                return;
            }
        };
        self.deliverer.call(function_id, payload).await;
    }

    /// Call one function with the event, observed or not (the dictation
    /// session's `output_function_id`).
    pub async fn deliver_direct<T: Serialize>(&self, function_id: &str, event: &T) {
        let payload = match serde_json::to_value(event) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(error = %e, "event serialization failed");
                return;
            }
        };
        self.deliverer.call(function_id, payload).await;
    }
}

#[cfg(test)]
pub mod test_support {
    use super::*;
    use std::sync::Mutex;

    /// Records every call, for tests. Reports every function as observed
    /// unless `observed` is false.
    pub struct RecordingDeliverer {
        pub observed: bool,
        pub calls: Mutex<Vec<(String, Value)>>,
    }

    impl Default for RecordingDeliverer {
        fn default() -> Self {
            Self {
                observed: true,
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl EventDeliverer for RecordingDeliverer {
        fn is_observed(&self, _function_id: &str) -> bool {
            self.observed
        }

        async fn call(&self, function_id: &str, payload: Value) {
            self.calls
                .lock()
                .unwrap()
                .push((function_id.to_string(), payload));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::RecordingDeliverer;
    use super::*;

    fn stopped(session_id: &str) -> SessionStoppedEvent {
        SessionStoppedEvent {
            session_id: session_id.into(),
            reason: "stopped".into(),
            timestamp_ms: 1,
        }
    }

    #[test]
    fn event_functions_follow_the_on_naming() {
        let ids: Vec<_> = EventKind::all()
            .iter()
            .map(EventKind::function_id)
            .collect();
        assert_eq!(
            ids,
            vec![
                "voice::on-transcript",
                "voice::on-session-started",
                "voice::on-session-stopped",
                "voice::on-call",
                "voice::on-model-progress",
                "voice::on-hotkey",
                "voice::on-settings-changed",
                "voice::on-choice",
            ]
        );
    }

    #[tokio::test]
    async fn emit_calls_the_event_function_with_the_event() {
        let recorder = Arc::new(RecordingDeliverer::default());
        let emitter = Emitter::new(recorder.clone());
        emitter
            .emit(EventKind::SessionStopped, &stopped("s2"))
            .await;
        let calls = recorder.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, ON_SESSION_STOPPED_FN);
        assert_eq!(calls[0].1["session_id"], "s2");
    }

    #[tokio::test]
    async fn emit_skips_an_unobserved_function() {
        let recorder = Arc::new(RecordingDeliverer {
            observed: false,
            ..RecordingDeliverer::default()
        });
        let emitter = Emitter::new(recorder.clone());
        emitter
            .emit(EventKind::SessionStopped, &stopped("s2"))
            .await;
        assert!(recorder.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn deliver_direct_calls_the_target_unobserved() {
        let recorder = Arc::new(RecordingDeliverer {
            observed: false,
            ..RecordingDeliverer::default()
        });
        let emitter = Emitter::new(recorder.clone());
        emitter
            .deliver_direct("my::transcript", &stopped("s1"))
            .await;
        let calls = recorder.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "my::transcript");
    }

    #[test]
    fn event_handlers_round_trip_the_event() {
        let event = TranscriptEvent {
            session_id: "d_1".into(),
            seq: 3,
            kind: TranscriptKind::Final,
            text: "hello".into(),
            segment: 0,
            timestamp_ms: 7,
            reason: None,
            problem: None,
            began: Some(Instant::now()),
        };
        let value = serde_json::to_value(&event).unwrap();
        let back: TranscriptEvent = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), value);
    }
}

/// A deliverer that observes nothing and drops every call; for speakers
/// built in tests.
pub struct NoopDeliverer;

#[async_trait]
impl EventDeliverer for NoopDeliverer {
    fn is_observed(&self, _function_id: &str) -> bool {
        false
    }

    async fn call(&self, _function_id: &str, _payload: Value) {}
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
