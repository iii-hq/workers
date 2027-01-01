//! The event functions this worker hosts, one per kind of browser event.
//! Each is private (only this worker calls it) and its handler returns the
//! event it is called with, so its observers observe the event. The worker
//! emits an event by calling its function with `CallAction::Void`; iii
//! delivers the call to every observer whose filters match, and the emitter
//! never waits for them.
//!
//! The frame, field and question events take `{ session_id? }` args: an observer with a
//! `session_id` receives that tab's frames only, and the frame pump encodes
//! nothing for a tab nobody watches. Every other function takes no args;
//! observers select a tab with a filter on `input.session_id`.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use iii_sdk::errors::Error;
use iii_sdk::{
    Call, CallAction, CallRequest, IIIClient, Keys, Match, ObserveRejection, Observer,
    RegisterFunction,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::profiles::TabProfile;
use crate::screen;
use crate::session::{AsleepBecause, Sessions};

pub const ON_SESSION_STARTED_FN: &str = "browser::on-session-started";
pub const ON_SESSION_STOPPED_FN: &str = "browser::on-session-stopped";
pub const ON_SESSION_UPDATED_FN: &str = "browser::on-session-updated";
pub const ON_STEP_FN: &str = "browser::on-step";
pub const ON_NAVIGATED_FN: &str = "browser::on-navigated";
pub const ON_CONSOLE_EVENT_FN: &str = "browser::on-console-event";
pub const ON_NETWORK_EVENT_FN: &str = "browser::on-network-event";
pub const ON_PICKED_FN: &str = "browser::on-picked";
pub const ON_HANDOFF_REQUESTED_FN: &str = "browser::on-handoff-requested";
pub const ON_HANDOFF_RESOLVED_FN: &str = "browser::on-handoff-resolved";
pub const ON_DOWNLOAD_CHANGED_FN: &str = "browser::on-download-changed";
pub const ON_RECORDING_CHANGED_FN: &str = "browser::on-recording-changed";
pub const ON_FRAME_EVENT_FN: &str = "browser::on-frame-event";
pub const ON_FIELD_EVENT_FN: &str = "browser::on-field-event";
pub const ON_ASK_EVENT_FN: &str = "browser::on-ask-event";
pub const ON_CHROMIUM_INSTALL_PROGRESS_FN: &str = "browser::on-chromium-install-progress";

/// The key an observer of `browser::on-frame-event`, `browser::on-field-event`
/// or `browser::on-ask-event` without a `session_id` is filed under: every call
/// of them lists it.
const ALL_SESSIONS: &str = "*";
/// The same for one that is no screen's, whose keys are apart from theirs.
const ALL_OPEN_SESSIONS: &str = "others|*";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    SessionStarted,
    SessionStopped,
    SessionUpdated,
    Step,
    Navigated,
    ConsoleEvent,
    NetworkEvent,
    Picked,
    HandoffRequested,
    HandoffResolved,
    DownloadChanged,
    RecordingChanged,
    FrameEvent,
    FieldEvent,
    AskEvent,
    ChromiumInstallProgress,
}

impl EventKind {
    /// The function this worker calls to emit the event.
    pub fn function_id(&self) -> &'static str {
        match self {
            EventKind::SessionStarted => ON_SESSION_STARTED_FN,
            EventKind::SessionStopped => ON_SESSION_STOPPED_FN,
            EventKind::SessionUpdated => ON_SESSION_UPDATED_FN,
            EventKind::Step => ON_STEP_FN,
            EventKind::Navigated => ON_NAVIGATED_FN,
            EventKind::ConsoleEvent => ON_CONSOLE_EVENT_FN,
            EventKind::NetworkEvent => ON_NETWORK_EVENT_FN,
            EventKind::Picked => ON_PICKED_FN,
            EventKind::HandoffRequested => ON_HANDOFF_REQUESTED_FN,
            EventKind::HandoffResolved => ON_HANDOFF_RESOLVED_FN,
            EventKind::DownloadChanged => ON_DOWNLOAD_CHANGED_FN,
            EventKind::RecordingChanged => ON_RECORDING_CHANGED_FN,
            EventKind::FrameEvent => ON_FRAME_EVENT_FN,
            EventKind::FieldEvent => ON_FIELD_EVENT_FN,
            EventKind::AskEvent => ON_ASK_EVENT_FN,
            EventKind::ChromiumInstallProgress => ON_CHROMIUM_INSTALL_PROGRESS_FN,
        }
    }

    pub fn all() -> [EventKind; 16] {
        [
            EventKind::SessionStarted,
            EventKind::SessionStopped,
            EventKind::SessionUpdated,
            EventKind::Step,
            EventKind::Navigated,
            EventKind::ConsoleEvent,
            EventKind::NetworkEvent,
            EventKind::Picked,
            EventKind::HandoffRequested,
            EventKind::HandoffResolved,
            EventKind::DownloadChanged,
            EventKind::RecordingChanged,
            EventKind::FrameEvent,
            EventKind::FieldEvent,
            EventKind::AskEvent,
            EventKind::ChromiumInstallProgress,
        ]
    }

    /// Whether observers choose the event's session with args
    /// (`{ session_id? }`) rather than with a filter.
    pub fn matched_by_session(&self) -> bool {
        matches!(
            self,
            EventKind::FrameEvent | EventKind::FieldEvent | EventKind::AskEvent
        )
    }

    /// The registration description: what happened, and how to observe it.
    pub fn description(&self) -> &'static str {
        match self {
            EventKind::SessionStarted => {
                "A browser tab opened and is ready. Returns the SessionStartedEvent it is called \
                 with. No args; filter on input.session_id. Private: only the browser worker \
                 calls it."
            }
            EventKind::SessionStopped => {
                "A browser tab closed for good (stopped, idle, expired, crashed, to make room, or closed by its \
                 own page). Returns the \
                 SessionStoppedEvent it is called with. No args; filter on input.session_id. \
                 Private: only the browser worker calls it."
            }
            EventKind::SessionUpdated => {
                "A browser tab woke up (page open again), went to sleep (page closed, tab kept), \
                 its page's title changed, somebody else has the page now (`holder`), more or fewer \
                 of its questions wait for whoever watches it (`asks`; observing this function \
                 doesn't count as watching), or the number of things wrong on it changed (`wrong`). Returns the SessionUpdatedEvent it is called with. \
                 No args; filter on input.session_id. Private: only the browser worker calls it."
            }
            EventKind::Step => {
                "An agent began something in a tab, ended it, or Chromium said what it is on: the \
                 step as it is now, by its id (browser::steps::read gives the last ones). Events \
                 may overtake one another, so go by step.rev, which rises with each change: of \
                 two with one id the higher is so, also after the step ended, as the next write \
                 in a row goes on with it. An id you don't have is a step of its own; steps are \
                 in the order of their ids. Returns the StepEvent it is called with. No args; filter on input.session_id. \
                 Private: only the browser worker calls it."
            }
            EventKind::Navigated => {
                "A tab's page committed a navigation. Returns the NavigatedEvent it is called \
                 with. No args; filter on input.session_id. Private: only the browser worker \
                 calls it."
            }
            EventKind::ConsoleEvent => {
                "A console/log/exception entry was captured on a tab's page (high volume). \
                 Returns the ConsoleEventPayload it is called with. No args; filter on \
                 input.session_id. Private: only the browser worker calls it."
            }
            EventKind::NetworkEvent => {
                "A network request was captured (completed or failed) on a tab's page. Returns \
                 the NetworkEventPayload it is called with. No args; filter on input.session_id. \
                 Private: only the browser worker calls it."
            }
            EventKind::Picked => {
                "The human picked an element in inspect mode. Returns the PickedEvent it is \
                 called with. No args; filter on input.session_id. Not for agents: a pick is \
                 theirs once the person sends it. Private: only the browser worker calls it."
            }
            EventKind::HandoffRequested => {
                "An agent asked a human for a step on a tab's page (CAPTCHA, 2FA, payment). \
                 Returns the HandoffRequestedEvent it is called with. No args; filter on \
                 input.session_id. Private: only the browser worker calls it."
            }
            EventKind::HandoffResolved => {
                "What an agent asked a human for is over (confirmed in page or by call, no longer \
                 waited for, or cancelled). Returns the HandoffResolvedEvent it is called with. No args; filter \
                 on input.session_id. Private: only the browser worker calls it."
            }
            EventKind::DownloadChanged => {
                "A download started, progressed, or finished in a tab. Returns the \
                 DownloadChangedEvent it is called with. No args; filter on input.session_id. \
                 Private: only the browser worker calls it."
            }
            EventKind::RecordingChanged => {
                "A recording of a tab started, finished (its video is ready, or what could be \
                 kept of it), failed (nothing was kept), was put in Storage, or was deleted, by \
                 hand or by the limits of the settings. Returns the RecordingChangedEvent it is \
                 called with. No args; filter on input.session_id or input.recording_id. \
                 Private: only the browser worker calls it."
            }
            EventKind::FrameEvent => {
                "Internal: a live screencast frame of a watched tab (console viewport plumbing, \
                 high volume). Returns the FrameEventPayload it is called with. Args \
                 { session_id? }: an observer with a session_id receives that tab's frames only, \
                 and every one of them: the engine queues what a slow viewer cannot take, so that \
                 one pulls instead (browser::frame with viewer_id and wait_ms). Private: only the \
                 browser worker calls it."
            }
            EventKind::FieldEvent => {
                "Internal: the field of a watched tab that has the focus, whole, whenever it \
                 changes (at most one each 50 ms), so that a phone's keyboard can write in it \
                 with browser::field::edit. A password's value is never in it. Returns the \
                 FieldEvent it is called with. Args { session_id? }: an observer with a \
                 session_id receives that tab's only. Private: only the browser worker calls it."
            }
            EventKind::AskEvent => {
                "What the page of a tab asks and nobody answered yet, whole, whenever it \
                 changes: alert, confirm, prompt, leaving a page, a list, a date, a colour, \
                 files. Answer with browser::ask::answer. Observing it says that somebody is \
                 there to answer: the page then waits for them, ten minutes at most, where the \
                 worker would answer by itself in a second. Returns the AskEvent it is called \
                 with. Args { session_id? }: an observer with a session_id receives that tab's \
                 only. Private: only the browser worker calls it."
            }
            EventKind::ChromiumInstallProgress => {
                "A browser::chromium::install job moved: a new phase (resolving, downloading, \
                 extracting, verifying, done, failed) or about 1% more bytes. Returns the \
                 InstallProgress it is called with. No args; filter on input.job_id or \
                 input.phase. Private: only the browser worker calls it."
            }
        }
    }

    /// The function's registration: private, its handler returns the event
    /// it is called with, and its request and response format are the
    /// event's schema.
    fn registration(&self) -> RegisterFunction {
        let source = match self {
            EventKind::SessionStarted => event_source::<SessionStartedEvent>(),
            EventKind::SessionStopped => event_source::<SessionStoppedEvent>(),
            EventKind::SessionUpdated => event_source::<SessionUpdatedEvent>(),
            EventKind::Step => event_source::<StepEvent>(),
            EventKind::Navigated => event_source::<NavigatedEvent>(),
            EventKind::ConsoleEvent => event_source::<ConsoleEventPayload>(),
            EventKind::NetworkEvent => event_source::<NetworkEventPayload>(),
            EventKind::Picked => event_source::<PickedEvent>(),
            EventKind::HandoffRequested => event_source::<HandoffRequestedEvent>(),
            EventKind::HandoffResolved => event_source::<HandoffResolvedEvent>(),
            EventKind::DownloadChanged => event_source::<DownloadChangedEvent>(),
            EventKind::RecordingChanged => event_source::<RecordingChangedEvent>(),
            EventKind::FrameEvent => {
                event_source::<FrameEventPayload>().args_format::<FrameEventArgs>()
            }
            EventKind::FieldEvent => event_source::<FieldEvent>().args_format::<FieldEventArgs>(),
            EventKind::AskEvent => event_source::<AskEvent>().args_format::<AskEventArgs>(),
            EventKind::ChromiumInstallProgress => event_source::<ChromiumInstallProgressEvent>(),
        };
        source.description(self.description())
    }
}

/// Args of a `browser::on-frame-event` observer. Unknown fields are refused
/// (`INVALID_ARGS`), so a misspelled key fails at `observe` instead of
/// receiving every tab's frames.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameEventArgs {
    /// Only this tab's frames. Without it, the observer receives every
    /// watched tab's frames.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// Args of a `browser::on-field-event` observer, held like
/// [`FrameEventArgs`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FieldEventArgs {
    /// Only this tab's field. Without it, the observer receives every watched
    /// tab's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// Args of a `browser::on-ask-event` observer, held like [`FrameEventArgs`].
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AskEventArgs {
    /// Only this tab's questions. Without it, the observer receives every
    /// tab's, and every tab's page waits for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// The JSON Schema of `T`, built the way iii-sdk builds a typed handler's
/// formats at registration.
fn schema_of<T: JsonSchema>() -> Value {
    serde_json::to_value(
        schemars::r#gen::SchemaSettings::draft07()
            .into_generator()
            .into_root_schema_for::<T>(),
    )
    .unwrap_or(Value::Null)
}

/// A private function whose handler returns the event it is called with.
/// The handler passes the JSON through untouched (a frame is ~100 KB of
/// base64), and the formats carry the event's schema.
fn event_source<E: JsonSchema>() -> RegisterFunction {
    let schema = schema_of::<E>();
    RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
        .request_format(schema.clone())
        .response_format(schema)
        .private()
}

/// Whether only the person's screens may be told of a call of this function with
/// this input.
type Hidden = dyn Fn(&str, &Value) -> bool + Send + Sync;

/// Frames, fields and questions: an observer with a `session_id` is filed under
/// it, one without under [`ALL_SESSIONS`]; a frame matches both its tab's
/// key and [`ALL_SESSIONS`]. Observers whose target is no screen's are filed
/// apart, and an event that is `hidden` matches none of theirs.
fn session_match(id: &'static str, hidden: Arc<Hidden>) -> Match {
    let others = |session_id: &str| format!("others|{session_id}");
    Match::keys(
        move |obs| {
            let session = obs.args_value().get("session_id").and_then(Value::as_str);
            match (session, screen::is_a_screens(obs.target())) {
                (Some(session_id), true) => Keys::from(session_id),
                (None, true) => Keys::from(ALL_SESSIONS),
                (Some(session_id), false) => Keys::from(others(session_id)),
                (None, false) => Keys::from(ALL_OPEN_SESSIONS),
            }
        },
        move |call| {
            let mut keys = vec![ALL_SESSIONS.to_string()];
            let session = call.input.get("session_id").and_then(Value::as_str);
            keys.extend(session.map(str::to_string));
            if !hidden(id, &call.input) {
                keys.push(ALL_OPEN_SESSIONS.to_string());
                keys.extend(session.map(others));
            }
            Keys::from(keys)
        },
    )
}

/// What happens in a profile that is closed to agents is told to the person's
/// own screens and to nobody else, whoever set the observer up. Asked anew for
/// every call, so a profile that is closed or opened counts from the next one on.
pub fn keep_to_screens(iii: &IIIClient, sessions: &Arc<Sessions>) {
    let sessions = Arc::downgrade(sessions);
    let hidden: Arc<Hidden> = Arc::new(move |function_id: &str, input: &Value| {
        sessions
            .upgrade()
            .is_none_or(|sessions| sessions.hidden_from_agents(function_id, input))
    });
    let events = EventKind::all().into_iter().filter_map(|kind| {
        let id = kind.function_id();
        if kind.matched_by_session() {
            iii.on_observation_match_for(id, session_match(id, hidden.clone()));
            None
        } else {
            Some(id)
        }
    });
    let functions = crate::functions::catalog()
        .into_iter()
        .map(|spec| spec.function_id);
    for id in events.chain(functions) {
        let hidden = hidden.clone();
        iii.on_observation_match_for(
            id,
            Match::predicate(move |obs, call| {
                screen::is_a_screens(obs.target()) || !hidden(id, &call.input)
            }),
        );
    }
}

/// Where every observer an agent sets up delivers (the harness's
/// `observer_deliver.rs`), whatever it does with the event.
const AGENTS_TARGET: &str = "harness::observer::deliver";
const NOT_FOR_AGENTS: &str = "the live picture, what a person picks and the field they are in are \
     for people who watch: an agent looks with browser::snapshot or browser::screenshot, and gets \
     a pick when the person sends it";

/// Register the event functions. The match hooks of those matched by session,
/// and the refusals of an agent's observer, are set by id first, so they see
/// every observer.
pub fn register_event_functions(iii: &IIIClient) {
    for kind in EventKind::all().iter().filter(|k| k.matched_by_session()) {
        let id = kind.function_id();
        iii.on_observation_match_for(id, session_match(id, Arc::new(|_, _| false)));
    }
    for kind in [
        EventKind::FrameEvent,
        EventKind::Picked,
        EventKind::FieldEvent,
    ] {
        iii.on_observer_added_for(kind.function_id(), |observer: Observer| async move {
            if observer.target() == AGENTS_TARGET {
                return Err(ObserveRejection::new("NOT_FOR_AGENTS", NOT_FOR_AGENTS));
            }
            Ok(())
        });
    }
    for kind in EventKind::all() {
        iii.register_function(kind.function_id(), kind.registration());
        tracing::debug!(
            function_id = kind.function_id(),
            "registered event function"
        );
    }
}

// ---------------------------------------------------------------------------
// Events (what each function returns, and its observers observe)
// ---------------------------------------------------------------------------

/// `browser::on-session-started` — a Chromium session is up and ready.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionStartedEvent {
    pub session_id: String,
    pub url: String,
    pub headless: bool,
    /// False when the opener asked for no live preview (`preview: false`
    /// on `sessions::start`); consoles then show no thumbnail for it.
    pub preview: bool,
    /// Of a window that a site opened: the tab whose page opened it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opener: Option<String>,
    /// With `opener`: whose act it was opened for. Who watches that tab goes to
    /// the new one, unless the page opened it on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<crate::field::By>,
    /// The conversation the tab was opened for, if any: see
    /// `browser::sessions::list`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    pub timestamp: i64,
}

/// `browser::on-session-stopped` — a tab closed for good; see `reason`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionStoppedEvent {
    pub session_id: String,
    /// One of `stopped`, `idle`, `expired`, `crashed`, `closed` by its page, or `make_room`: an
    /// incognito tab closed because another profile's browser needed the room
    /// (`max_browsers`).
    pub reason: String,
    pub timestamp: i64,
}

/// `browser::on-session-updated` — a tab woke up (`active: true`, its page is
/// open again), went to sleep (`active: false`, page closed, tab kept), its
/// live page's title changed (`active: true`; reported by an in-page title
/// watcher the page cannot see), its `holder` or its `asks` did, or how many
/// things are wrong on it (what goes wrong within a second comes in one event).
/// The tab strip re-reads `browser::sessions::list` on this; URL moves arrive as
/// `browser::on-navigated`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionUpdatedEvent {
    pub session_id: String,
    pub active: bool,
    pub url: String,
    pub title: String,
    /// The browser profile the tab is in; absent for the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<TabProfile>,
    /// Why the tab sleeps, when it was not left alone: `make_room` (another
    /// profile's browser needed the room, `max_browsers`) or `crashed` (the
    /// browser of its profile died). Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asleep_because: Option<AsleepBecause>,
    /// Who has the page now, as in `browser::sessions::list`. Null: nobody.
    #[serde(default)]
    pub holder: Option<crate::holder::Holder>,
    /// How many questions of the page wait for the person who watches it, as in
    /// `browser::sessions::list`.
    #[serde(default)]
    pub asks: u32,
    /// Things that went wrong on the page since it was opened, as in
    /// `browser::sessions::list`.
    #[serde(default)]
    pub wrong: u64,
    pub timestamp: i64,
}

/// `browser::on-navigated` — the session's page committed a navigation.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NavigatedEvent {
    pub session_id: String,
    pub url: String,
    pub timestamp: i64,
}

/// `browser::on-step` — an agent began something in a tab, or ended it. Several
/// for one step: it is the same one as long as its `id` is.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StepEvent {
    pub session_id: String,
    pub step: crate::steps::Step,
}

/// `browser::on-download-changed` — a download in the session started,
/// progressed, or finished. The durable record is `browser::downloads::list`;
/// this is the nudge to re-list.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DownloadChangedEvent {
    pub session_id: String,
    pub timestamp: i64,
}

/// What happened to a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RecordingChange {
    Started,
    /// It has its video; `browser::recording::get` says whether it is whole.
    Finished,
    /// It ended with nothing to play, and is gone from the list.
    Failed,
    /// It has a copy in Storage.
    Kept,
    Deleted,
}

/// `browser::on-recording-changed` — the list of recordings changed. The
/// durable record is `browser::recording::list`; this is the nudge to
/// re-list. Nothing is called while a recording merely goes on.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecordingChangedEvent {
    pub recording_id: String,
    pub session_id: String,
    /// The browser profile the tab was in, by its id; absent for an incognito
    /// tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub change: RecordingChange,
    /// Who began it. Absent for one of an older worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<crate::recorder::starter::StartedBy>,
    pub timestamp: i64,
}

/// `browser::on-frame-event` — one live screencast frame of a watched tab,
/// the picture the console viewport paints. Internal console-UI plumbing and
/// high-volume (up to 30 a second, base64 JPEG): observe with
/// `{ session_id }` args, and only while a viewer is on screen. The engine
/// queues the frames an observer cannot take yet (up to 1,024, whatever its
/// `max_in_flight`), so a viewer that may be on a slow network asks for each
/// picture instead (`browser::frame` with `viewer_id` and `wait_ms`).
/// `browser::frame` also reads the newest frame once for the first paint.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FrameEventPayload {
    pub session_id: String,
    /// Base64 JPEG.
    pub frame: String,
    /// Page-viewport size the frame maps to (input coordinate space).
    pub width: u32,
    pub height: u32,
    /// Monotonic per-tab cursor; a viewer ignores frames older than the last
    /// one it painted.
    pub frame_seq: u64,
    pub timestamp: i64,
}

/// `browser::on-console-event` — one console/log/exception entry was
/// captured. High-volume: observe with an `input.session_id` filter and
/// debounce on the consumer side; the durable record is the ring buffer
/// behind `browser::console::read`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ConsoleEventPayload {
    pub session_id: String,
    pub entry: crate::session::ConsoleEntry,
}

/// `browser::on-network-event` — one network request was captured (completed
/// or failed). Symmetric with `browser::on-console-event`; the durable record
/// is the ring buffer behind `browser::network::read`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NetworkEventPayload {
    pub session_id: String,
    pub entry: crate::session::NetworkEntry,
}

/// `browser::on-picked` — the human picked an element in inspect mode
/// (`browser::pick::start`). Carries everything a chat composer needs to
/// describe the element, plus a `ref` that `browser::act` and
/// `browser::evaluate` accept directly.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PickedEvent {
    pub session_id: String,
    pub element: PickedElement,
    pub timestamp: i64,
}

/// `browser::on-handoff-requested` — an agent asked a human for a step on a
/// tab's page (CAPTCHA, 2FA, payment). The console surfaces this beside the
/// live viewport; resolve it with `browser::handoff::confirm` (or the
/// human clicks the banner in a tab that has its own window). A viewer that
/// was not there yet reads it from `browser::sessions::list`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HandoffRequestedEvent {
    pub session_id: String,
    pub handoff_id: String,
    /// What the human must do.
    pub instructions: String,
    /// The words on the button that confirms.
    pub confirm_label: String,
    pub timestamp: i64,
}

/// `browser::on-handoff-resolved` — what an agent asked a human for is over,
/// however it ended. The console clears its banner on this; `via` is `in_page`,
/// `confirm_call`, `timeout` (no call waited for it for ten minutes), or
/// `cancelled` (the tab closed, or the agent asked for something else).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HandoffResolvedEvent {
    pub session_id: String,
    pub handoff_id: String,
    pub via: String,
    pub timestamp: i64,
}

use crate::chromium::install::InstallProgress as ChromiumInstallProgressEvent;
/// `browser::on-chromium-install-progress` returns
/// [`crate::chromium::install::InstallProgress`]: `{ job_id, phase, version?,
/// bytes_done, bytes_total?, path?, error?, hint?, timestamp }`. It is not a
/// session event and carries no `session_id`.
pub use crate::field::{FieldEvent, ask::AskEvent};

/// The element payload inside `browser::on-picked`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PickedElement {
    /// Stable ref usable with `browser::act` / `browser::evaluate` until the
    /// next navigation.
    pub r#ref: String,
    /// Lowercase tag name (`button`, `input`, …).
    pub tag: String,
    /// Flattened `name="value"` attribute pairs.
    pub attributes: HashMap<String, String>,
    /// Outer HTML, truncated.
    pub outer_html: String,
    /// Trimmed innerText, truncated.
    pub text: String,
    /// Viewport-space bounding box.
    pub bounds: Bounds,
    /// Page URL at pick time.
    pub url: String,
    /// Most recent console errors at pick time (newest last).
    pub console_recent: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

// ---------------------------------------------------------------------------
// Emission
// ---------------------------------------------------------------------------

/// Where emitted events go: the event functions on the bus in production, a
/// recorder in tests.
#[async_trait]
pub trait EventSink: Send + Sync {
    /// Whether an event of `kind` for `session_id` would reach any observer.
    fn is_observed(&self, kind: EventKind, session_id: &str) -> bool;
    /// Call `kind`'s function with `event`. Returns without waiting for the
    /// observers.
    async fn call(&self, kind: EventKind, event: Value);
}

/// Calls the event functions on the bus with `CallAction::Void`. The
/// functions are this worker's own, so each call runs in-process and the
/// observers are reported to the engine without waiting for them. Failures
/// are logged and swallowed: an event is never worth failing the pump that
/// produced it.
pub struct IiiSink {
    iii: Arc<IIIClient>,
}

impl IiiSink {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self { iii }
    }
}

#[async_trait]
impl EventSink for IiiSink {
    fn is_observed(&self, kind: EventKind, session_id: &str) -> bool {
        if kind.matched_by_session() {
            let call = Call {
                input: json!({ "session_id": session_id }),
                ..Call::default()
            };
            self.iii.is_observed_for(kind.function_id(), &call)
        } else {
            self.iii.is_observed(kind.function_id())
        }
    }

    async fn call(&self, kind: EventKind, event: Value) {
        let res = self
            .iii
            .call(CallRequest {
                function_id: kind.function_id().to_string(),
                payload: event,
                action: Some(CallAction::Void),
                timeout_ms: None,
            })
            .await;
        if let Err(e) = res {
            tracing::warn!(function_id = kind.function_id(), error = %e, "event call failed");
        }
    }
}

/// Emits events: nothing is serialized or called for an event nobody
/// observes.
pub struct Emitter {
    sink: Arc<dyn EventSink>,
}

impl Emitter {
    pub fn new(sink: Arc<dyn EventSink>) -> Self {
        Self { sink }
    }

    /// The production emitter: [`IiiSink`] over `iii`.
    pub fn for_iii(iii: Arc<IIIClient>) -> Self {
        Self::new(Arc::new(IiiSink::new(iii)))
    }

    /// Whether an event of `kind` for this session would reach anyone, so a
    /// producer can skip building it (copying a frame, say).
    pub fn is_observed(&self, kind: EventKind, session_id: &str) -> bool {
        self.sink.is_observed(kind, session_id)
    }

    /// Call `kind`'s function with `payload` when anyone observes it.
    /// `session_id` is the tab the event belongs to (`""` for an event of no
    /// tab); it picks the observers of a function matched by session.
    pub async fn emit<T: Serialize>(&self, kind: EventKind, session_id: &str, payload: &T) {
        // Check before serializing: on the high-volume console pump, an
        // unobserved session must not pay the payload serialization cost.
        if !self.sink.is_observed(kind, session_id) {
            return;
        }
        let event = match serde_json::to_value(payload) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(function_id = kind.function_id(), error = %e, "event failed to serialize");
                return;
            }
        };
        self.sink.call(kind, event).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Observes the kinds in `observed` (for the kind matched by session,
    /// only the sessions in `sessions`) and records every call.
    #[derive(Default)]
    struct Recorder {
        observed: Vec<EventKind>,
        sessions: Vec<String>,
        calls: Mutex<Vec<(String, Value)>>,
    }

    #[async_trait]
    impl EventSink for Recorder {
        fn is_observed(&self, kind: EventKind, session_id: &str) -> bool {
            self.observed.contains(&kind)
                && (!kind.matched_by_session() || self.sessions.iter().any(|s| s == session_id))
        }

        async fn call(&self, kind: EventKind, event: Value) {
            self.calls
                .lock()
                .unwrap()
                .push((kind.function_id().to_string(), event));
        }
    }

    fn navigated(session_id: &str) -> NavigatedEvent {
        NavigatedEvent {
            session_id: session_id.to_string(),
            url: "http://localhost:3000".to_string(),
            timestamp: 0,
        }
    }

    #[test]
    fn function_ids_are_the_on_form_of_each_event() {
        let ids: Vec<&str> = EventKind::all()
            .iter()
            .map(EventKind::function_id)
            .collect();
        assert_eq!(
            ids,
            [
                "browser::on-session-started",
                "browser::on-session-stopped",
                "browser::on-session-updated",
                "browser::on-step",
                "browser::on-navigated",
                "browser::on-console-event",
                "browser::on-network-event",
                "browser::on-picked",
                "browser::on-handoff-requested",
                "browser::on-handoff-resolved",
                "browser::on-download-changed",
                "browser::on-recording-changed",
                "browser::on-frame-event",
                "browser::on-field-event",
                "browser::on-ask-event",
                "browser::on-chromium-install-progress",
            ]
        );
    }

    #[test]
    fn only_the_frame_field_and_ask_functions_take_args() {
        for kind in EventKind::all() {
            assert_eq!(
                kind.matched_by_session(),
                matches!(
                    kind,
                    EventKind::FrameEvent | EventKind::FieldEvent | EventKind::AskEvent
                ),
                "{kind:?}"
            );
        }
    }

    /// The harness may rename it: the refusal has to follow.
    #[test]
    fn an_agents_observer_is_known_by_the_harness_own_target() {
        let source = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../harness/src/functions/observer_deliver.rs"
        );
        let harness = std::fs::read_to_string(source).expect("the harness, beside this worker");
        let target = format!("pub const DELIVER_ID: &str = \"{AGENTS_TARGET}\";");
        assert!(harness.contains(&target), "no `{target}` in {source}");
    }

    #[test]
    fn frame_args_refuse_unknown_keys() {
        let err = serde_json::from_value::<FrameEventArgs>(json!({ "sesion_id": "b1" }))
            .unwrap_err()
            .to_string();
        assert!(err.contains("sesion_id"), "{err}");
        let args: FrameEventArgs = serde_json::from_value(json!({})).unwrap();
        assert!(args.session_id.is_none());
        let schema = schema_of::<FrameEventArgs>();
        assert_eq!(schema["additionalProperties"], json!(false));
    }

    #[test]
    fn event_schemas_are_typed() {
        let schema = schema_of::<NavigatedEvent>();
        assert_eq!(schema["type"], "object");
        let mut required: Vec<&str> = schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        required.sort_unstable();
        assert_eq!(required, ["session_id", "timestamp", "url"]);
    }

    #[tokio::test]
    async fn emit_calls_the_function_of_an_observed_event() {
        let recorder = Arc::new(Recorder {
            observed: vec![EventKind::Navigated],
            ..Recorder::default()
        });
        let emitter = Emitter::new(recorder.clone());
        emitter
            .emit(EventKind::Navigated, "b1", &navigated("b1"))
            .await;
        emitter
            .emit(
                EventKind::DownloadChanged,
                "b1",
                &DownloadChangedEvent {
                    session_id: "b1".to_string(),
                    timestamp: 0,
                },
            )
            .await;

        let calls = recorder.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 1, "an unobserved event is not called");
        assert_eq!(calls[0].0, ON_NAVIGATED_FN);
        assert_eq!(calls[0].1["session_id"], "b1");
    }

    #[tokio::test]
    async fn frames_are_emitted_only_for_watched_sessions() {
        let recorder = Arc::new(Recorder {
            observed: vec![EventKind::FrameEvent],
            sessions: vec!["b1".to_string()],
            ..Recorder::default()
        });
        let emitter = Emitter::new(recorder.clone());
        assert!(emitter.is_observed(EventKind::FrameEvent, "b1"));
        assert!(!emitter.is_observed(EventKind::FrameEvent, "b2"));
        for session_id in ["b1", "b2"] {
            emitter
                .emit(
                    EventKind::FrameEvent,
                    session_id,
                    &FrameEventPayload {
                        session_id: session_id.to_string(),
                        frame: String::new(),
                        width: 1,
                        height: 1,
                        frame_seq: 1,
                        timestamp: 0,
                    },
                )
                .await;
        }
        let calls = recorder.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, ON_FRAME_EVENT_FN);
        assert_eq!(calls[0].1["session_id"], "b1");
    }
}
