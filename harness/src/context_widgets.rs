//! `harness::context-widgets`: what the workers know of a conversation, for
//! the pane beside it in the iii app.
//!
//! A worker's native app may declare a widget for the Context of a
//! conversation (`context` in the native UI's catalogue): `of`, a function of
//! its own that is asked with `{session_id}`, and `on`, its event that says
//! when to ask again. The clients ask here, once for all of them: the harness
//! asks every worker that declares one, each for [`Timings::within`] at most,
//! leaves out who knows nothing, and asks for one conversation again only
//! after [`Timings::again`]. Who is slow doesn't hold up the others: past
//! [`Timings::first`] the answer goes out without it, and
//! `harness::on-context-widgets-changed` follows when it says something.
//!
//! The workers' events are observed only while that event is.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use iii_sdk::protocol::{CallRequest, Capture};
use iii_sdk::{IIIClient, Observer, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::observers::Kept;

pub const LIST_ID: &str = "harness::context-widgets";
pub const LIST_DESC: &str = "Internal control-plane: what the workers know of a conversation, for the Context beside it. \
     Asks every worker whose native app declares a widget there (2 s each at most, one ask in 2 s for each \
     conversation) and answers { widgets: [{ ns, widget, params, line, quiet, pip? }] }; a worker that knows \
     nothing, fails or is late is left out.";
pub const ON_CHANGED_ID: &str = "harness::on-context-widgets-changed";
const ON_CHANGED_DESC: &str = "Called when what the workers know of a conversation may be another thing now: \
     { session_id }. Only for a conversation that harness::context-widgets was asked about, which is what to ask \
     again; at most once in 2 s for each.";
/// The target of the workers' own events.
pub const ON_WORKER_CHANGED_ID: &str = "harness::on-context-widget-of-changed";
const ON_WORKER_CHANGED_DESC: &str = "Internal: a worker says that what it knows of a conversation changed (an observer of its context.on).";

/// The id of a worker's native app: `<ns>` and this.
const NATIVE_UI: &str = "::native-ui";
const LIST_FUNCTIONS: &str = "engine::functions::list";
const LIST_FUNCTIONS_MS: u64 = 5_000;
/// How long what the workers declare is believed with no news of the registry.
const DECLARED_FOR: Duration = Duration::from_secs(60);
/// Widgets asked for one conversation.
const MOST: usize = 32;
/// catalog.json of the native UI: `limits.maxContextBytes`, `maxContextLineChars`.
const MAX_ANSWER_BYTES: usize = 32 * 1024;
const MAX_LINE_CHARS: usize = 120;
/// Conversations whose last answer is kept, the ones asked about last.
const SESSIONS: usize = 64;

/// How long things take, here so that a test can take less.
#[derive(Debug, Clone, Copy)]
pub struct Timings {
    /// One ask, and one event, in this long for a conversation.
    pub again: Duration,
    /// What one worker has to answer.
    pub within: Duration,
    /// How long an answer waits for all of them.
    pub first: Duration,
    /// Changes closer together than this are told once.
    pub settle: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            again: Duration::from_secs(2),
            within: Duration::from_secs(2),
            first: Duration::from_millis(600),
            settle: Duration::from_millis(100),
        }
    }
}

// ── wire shapes ──

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ContextWidgetsRequest {
    pub session_id: String,
}

/// How far something is, for the squares in the conversation's header while
/// its Context is closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Pip {
    pub done: u64,
    pub all: u64,
    /// The same as a sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// One worker's widget with something to show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContextWidget {
    /// The worker's namespace, as in `<ns>::native-ui`.
    pub ns: String,
    /// The widget's id in its native app.
    pub widget: String,
    /// What the widget draws.
    pub params: Map<String, Value>,
    /// The same in one line; with `quiet`, what follows the worker's name.
    pub line: String,
    /// There is nothing new to tell.
    pub quiet: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pip: Option<Pip>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContextWidgetsResponse {
    pub widgets: Vec<ContextWidget>,
}

/// `harness::on-context-widgets-changed`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ContextWidgetsChanged {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Ack {
    pub ok: bool,
}

// ── what the workers declare ──

/// A widget of a worker, for the Context.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Declared {
    ns: String,
    widget: String,
    of: String,
    on: Option<String>,
}

/// The widgets for the Context in the rows of `engine::functions::list`, by
/// worker and in each one's order. A function that isn't the worker's own is
/// never asked: the harness would call it in its own name.
fn declared_in(list: &Value, namespace: &str) -> Vec<Declared> {
    let mut found = Vec::new();
    let rows = list["functions"].as_array().into_iter().flatten();
    for row in rows {
        let id = row["function_id"].as_str().unwrap_or_default();
        let Some(ns) = id.strip_suffix(NATIVE_UI).filter(|ns| !ns.is_empty()) else {
            continue;
        };
        if row["namespace"].as_str().is_some_and(|of| of != namespace) {
            continue;
        }
        let own = |function: &Value| {
            let function = function.as_str()?;
            let rest = function.strip_prefix(ns)?.strip_prefix("::")?;
            (!rest.is_empty()).then(|| function.to_string())
        };
        let widgets = &row["metadata"]["native_ui"]["widgets"];
        for widget in widgets.as_array().into_iter().flatten() {
            let places = widget["places"].as_array().into_iter().flatten();
            if !places.into_iter().any(|place| place == "context") {
                continue;
            }
            let (Some(name), Some(of)) = (widget["id"].as_str(), own(&widget["context"]["of"]))
            else {
                continue;
            };
            found.push(Declared {
                ns: ns.to_string(),
                widget: name.to_string(),
                of,
                on: own(&widget["context"]["on"]),
            });
        }
    }
    // Stable, so each worker's widgets stay in the order it gave them.
    found.sort_by(|a, b| a.ns.cmp(&b.ns));
    found.truncate(MOST);
    found
}

/// What the workers declare now; the last that was read when it can't be.
async fn declared(deps: &Deps) -> Arc<Vec<Declared>> {
    let hub = &deps.context_widgets;
    let version = *crate::discovery::subscribe_changes().borrow();
    let mut known = hub.0.declared.lock().await;
    if let Some(known) = known.as_ref()
        && known.version == version
        && known.at.elapsed() < DECLARED_FOR
    {
        return known.widgets.clone();
    }
    let listed = deps.iii.call(CallRequest {
        function_id: LIST_FUNCTIONS.into(),
        payload: json!({ "include_internal": true, "search": NATIVE_UI }),
        action: None,
        timeout_ms: Some(LIST_FUNCTIONS_MS),
    });
    match listed.await {
        Ok(list) => {
            let widgets = declared_in(&list, &crate::clients::engine::own_namespace());
            let widgets = Arc::new(widgets);
            *known = Some(Known {
                version,
                at: Instant::now(),
                widgets: widgets.clone(),
            });
            widgets
        }
        Err(error) => {
            tracing::warn!(%error, "which workers have a widget for the Context could not be read");
            known
                .as_ref()
                .map(|known| known.widgets.clone())
                .unwrap_or_default()
        }
    }
}

struct Known {
    version: u64,
    at: Instant,
    widgets: Arc<Vec<Declared>>,
}

// ── one answer ──

/// What `of` answered as a widget; `None` when it knows nothing, or answers
/// what no client can read.
fn widget_of(declared: &Declared, answer: Value) -> Option<ContextWidget> {
    #[derive(Deserialize)]
    struct Answer {
        params: Map<String, Value>,
        line: String,
        #[serde(default)]
        quiet: Option<bool>,
        #[serde(default)]
        pip: Option<Value>,
    }
    if answer.is_null() {
        return None;
    }
    let refuse = |why: &str| {
        tracing::debug!(function = %declared.of, why, "its answer for the Context is left out");
    };
    let size = serde_json::to_vec(&answer).map_or(usize::MAX, |bytes| bytes.len());
    if size > MAX_ANSWER_BYTES {
        refuse("it is over 32 KiB");
        return None;
    }
    let Ok(answer) = serde_json::from_value::<Answer>(answer) else {
        refuse("it isn't { params, line }");
        return None;
    };
    let line = answer.line.trim();
    if line.is_empty() || line.chars().count() > MAX_LINE_CHARS || line.contains('\n') {
        refuse("its line isn't one of 1 to 120 characters");
        return None;
    }
    let pip = answer.pip.and_then(|pip| serde_json::from_value(pip).ok());
    let pip = pip.filter(|pip: &Pip| pip.all > 0 && pip.done <= pip.all);
    Some(ContextWidget {
        ns: declared.ns.clone(),
        widget: declared.widget.clone(),
        params: answer.params,
        line: line.to_string(),
        quiet: answer.quiet.unwrap_or(false),
        pip,
    })
}

/// One worker asked in one round.
struct Slot {
    declared: Declared,
    /// What it said the time before: it stands while this answer is awaited.
    before: Option<ContextWidget>,
    now: OnceLock<Option<ContextWidget>>,
}

/// All of them asked once, for one conversation.
struct Round {
    at: Instant,
    slots: Vec<Slot>,
}

impl Round {
    fn new(declared: &[Declared], before: Option<&Round>) -> Self {
        let said = |of: &Declared| {
            let slot = before?.slots.iter().find(|slot| slot.declared == *of)?;
            slot.said().cloned()
        };
        let slots = declared.iter().map(|declared| Slot {
            before: said(declared),
            declared: declared.clone(),
            now: OnceLock::new(),
        });
        Self {
            at: Instant::now(),
            slots: slots.collect(),
        }
    }

    fn said(&self) -> ContextWidgetsResponse {
        let said = self.slots.iter().filter_map(|slot| slot.said().cloned());
        ContextWidgetsResponse {
            widgets: said.collect(),
        }
    }

    async fn ask(&self, iii: &IIIClient, session_id: &str, within: Duration) {
        let asks = self.slots.iter().map(|slot| async {
            let request = iii.call(CallRequest {
                function_id: slot.declared.of.clone(),
                payload: json!({ "session_id": session_id }),
                action: None,
                timeout_ms: Some(within.as_millis() as u64),
            });
            let answer = match tokio::time::timeout(within, request).await {
                Ok(Ok(answer)) => widget_of(&slot.declared, answer),
                Ok(Err(error)) => {
                    tracing::debug!(function = %slot.declared.of, %error, "it could not say what it knows of a conversation");
                    None
                }
                Err(_) => {
                    tracing::debug!(function = %slot.declared.of, "it took too long to say what it knows of a conversation");
                    None
                }
            };
            let _ = slot.now.set(answer);
        });
        futures_util::future::join_all(asks).await;
    }
}

impl Slot {
    fn said(&self) -> Option<&ContextWidget> {
        match self.now.get() {
            Some(now) => now.as_ref(),
            None => self.before.as_ref(),
        }
    }
}

// ── the conversations asked about ──

/// A conversation somebody asked about.
struct Session {
    /// Held while it is asked about: who comes meanwhile gets that answer.
    round: tokio::sync::Mutex<Option<Arc<Round>>>,
    told: Mutex<Told>,
}

struct Told {
    /// When it was last asked about, or its change last told.
    last: Option<Instant>,
    /// An event for it is on its way.
    pending: bool,
    used: Instant,
}

#[derive(Default)]
struct Inner {
    timings: Timings,
    declared: tokio::sync::Mutex<Option<Known>>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    following: tokio::sync::Mutex<Option<Following>>,
}

/// What is observed while the harness's event is.
struct Following {
    /// By the workers' event.
    events: BTreeMap<String, Kept>,
    looking: tokio::task::JoinHandle<()>,
}

#[derive(Clone, Default)]
pub struct Hub(Arc<Inner>);

impl Hub {
    pub fn with_timings(timings: Timings) -> Self {
        Self(Arc::new(Inner {
            timings,
            ..Inner::default()
        }))
    }

    fn sessions(&self) -> MutexGuard<'_, HashMap<String, Arc<Session>>> {
        self.0.sessions.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn session(&self, id: &str) -> Arc<Session> {
        let mut sessions = self.sessions();
        let session = sessions.entry(id.to_string()).or_insert_with(|| {
            Arc::new(Session {
                round: tokio::sync::Mutex::new(None),
                told: Mutex::new(Told {
                    last: None,
                    pending: false,
                    used: Instant::now(),
                }),
            })
        });
        let session = session.clone();
        session.told().used = Instant::now();
        while sessions.len() > SESSIONS {
            let oldest = (sessions.iter()).min_by_key(|(_, session)| session.told().used);
            let Some(oldest) = oldest.map(|(id, _)| id.clone()) else {
                break;
            };
            sessions.remove(&oldest);
        }
        session
    }

    fn known(&self, id: Option<&str>) -> Vec<(String, Arc<Session>)> {
        let sessions = self.sessions();
        let known = sessions
            .iter()
            .filter(|(of, _)| id.is_none_or(|id| id == *of));
        known
            .map(|(id, session)| (id.clone(), session.clone()))
            .collect()
    }

    /// Forget a conversation that was deleted.
    pub fn forget(&self, session_id: &str) {
        self.sessions().remove(session_id);
    }
}

impl Session {
    fn told(&self) -> MutexGuard<'_, Told> {
        self.told.lock().unwrap_or_else(|p| p.into_inner())
    }
}

pub async fn list(
    deps: &Deps,
    request: ContextWidgetsRequest,
) -> Result<ContextWidgetsResponse, HarnessError> {
    let timings = deps.context_widgets.0.timings;
    let session = deps.context_widgets.session(&request.session_id);
    let mut last = session.round.lock().await;
    if let Some(round) = last
        .as_ref()
        .filter(|round| round.at.elapsed() < timings.again)
    {
        return Ok(round.said());
    }
    let declared = declared(deps).await;
    let round = Arc::new(Round::new(&declared, last.as_deref()));
    *last = Some(round.clone());
    session.told().last = Some(round.at);
    if declared.is_empty() {
        return Ok(ContextWidgetsResponse::default());
    }
    let (deps, session_id) = (deps.clone(), request.session_id);
    let (whole, is_whole) = tokio::sync::oneshot::channel::<()>();
    let (given, was_given) = tokio::sync::oneshot::channel::<ContextWidgetsResponse>();
    let asked = round.clone();
    tokio::spawn(async move {
        asked.ask(&deps.iii, &session_id, timings.within).await;
        let _ = whole.send(());
        // Who went on without a late answer is told that it is there.
        if let Ok(given) = was_given.await
            && given != asked.said()
        {
            changed(&deps, Some(&session_id), When::Now);
        }
    });
    let _ = tokio::time::timeout(timings.first, is_whole).await;
    let said = round.said();
    let _ = given.send(said.clone());
    Ok(said)
}

// ── who is told ──

/// When to tell a change.
#[derive(Clone, Copy, PartialEq)]
enum When {
    /// The answer that is kept has it already.
    Now,
    /// The workers have to be asked again, which is not before
    /// [`Timings::again`].
    Again,
}

/// Say that what is known of a conversation, or of all of them, may be
/// another thing: once for whatever comes until it is told.
fn changed(deps: &Deps, session_id: Option<&str>, when: When) {
    if !deps.iii.is_observed(ON_CHANGED_ID) {
        return;
    }
    let timings = deps.context_widgets.0.timings;
    for (session_id, session) in deps.context_widgets.known(session_id) {
        let wait = {
            let mut told = session.told();
            if std::mem::replace(&mut told.pending, true) {
                continue;
            }
            let since = told.last.map_or(timings.again, |last| last.elapsed());
            match when {
                When::Now => timings.settle,
                When::Again => timings.again.saturating_sub(since).max(timings.settle),
            }
        };
        let deps = deps.clone();
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            {
                let mut told = session.told();
                told.pending = false;
                told.last = Some(Instant::now());
            }
            let event = json!(ContextWidgetsChanged { session_id });
            crate::events::emit_void(&deps.iii, ON_CHANGED_ID, event).await;
        });
    }
}

/// A worker's event: of one conversation when it names one, else of every
/// one that was asked about. The engine gives what the event was called with
/// as `input` and `output`, unless the worker sends the event itself.
pub async fn on_worker_changed(deps: &Deps, delivered: Value) -> Result<Ack, HarnessError> {
    let whole = [&delivered["output"], &delivered["input"], &delivered];
    let session_id = whole.iter().find_map(|event| event["session_id"].as_str());
    changed(deps, session_id, When::Again);
    Ok(Ack { ok: true })
}

/// The event with its hooks, before the functions.
pub fn register_event(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    let on_added = deps.clone();
    iii.on_observer_added_for(ON_CHANGED_ID, move |observer: Observer| {
        let deps = on_added.clone();
        async move {
            crate::events::refuse_spawn_target(observer.clone()).await?;
            tokio::spawn(async move {
                if observer.accepted().await.is_ok() {
                    follow(&deps).await;
                }
            });
            Ok(())
        }
    });
    let on_removed = deps.clone();
    iii.on_observer_removed_for(ON_CHANGED_ID, move |_observer: Observer| {
        let deps = on_removed.clone();
        async move { follow(&deps).await }
    });
    iii.register_function(
        ON_CHANGED_ID,
        crate::events::event_registration(
            ON_CHANGED_DESC,
            crate::surface::schema_value::<ContextWidgetsChanged>(),
        ),
    );
}

/// The two functions.
pub fn register(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    crate::functions::register_internal(
        iii,
        deps,
        LIST_ID,
        LIST_DESC,
        |deps, request| async move { list(&deps, request).await },
    );
    crate::functions::register_internal(
        iii,
        deps,
        ON_WORKER_CHANGED_ID,
        ON_WORKER_CHANGED_DESC,
        |deps, delivered: Value| async move { on_worker_changed(&deps, delivered).await },
    );
}

/// Observe the workers' events while the harness's is observed, and only
/// then. Called on every observer that comes or goes.
async fn follow(deps: &Deps) {
    let mut following = deps.context_widgets.0.following.lock().await;
    let wanted = deps.iii.is_observed(ON_CHANGED_ID);
    if wanted && following.is_none() {
        *following = Some(Following {
            events: BTreeMap::new(),
            looking: tokio::spawn(look_around(deps.clone())),
        });
    } else if !wanted && let Some(followed) = following.take() {
        followed.looking.abort();
        for kept in followed.events.into_values() {
            leave(kept).await;
        }
    }
}

async fn leave(kept: Kept) {
    if let Err(error) = kept.dispose().await {
        tracing::debug!(%error, "an event of a widget of the Context could not be left");
    }
}

/// Look who declares what each time the registry changes, and tell when it is
/// another list: a worker came, left or was updated.
async fn look_around(deps: Deps) {
    let mut registry = crate::discovery::subscribe_changes();
    let mut before: Option<Arc<Vec<Declared>>> = None;
    loop {
        registry.mark_unchanged();
        let now = declared(&deps).await;
        observe_all(&deps, &now).await;
        if before
            .replace(now.clone())
            .is_some_and(|before| before != now)
        {
            changed(&deps, None, When::Again);
        }
        if registry.changed().await.is_err() {
            return;
        }
    }
}

async fn observe_all(deps: &Deps, declared: &[Declared]) {
    let gone: Vec<Kept> = {
        let mut following = deps.context_widgets.0.following.lock().await;
        let Some(following) = following.as_mut() else {
            return;
        };
        let wanted = declared.iter().filter_map(|declared| declared.on.as_ref());
        let wanted: Vec<&String> = wanted.collect();
        for event in &wanted {
            following.events.entry((*event).clone()).or_insert_with(|| {
                let (iii, event) = (deps.iii.clone(), (*event).clone());
                crate::observers::keep(move || {
                    let source = Source::function(event.clone());
                    let source = source.capture([Capture::Input, Capture::Output]);
                    iii.observe(source, ON_WORKER_CHANGED_ID)
                })
            });
        }
        let known: Vec<String> = following.events.keys().cloned().collect();
        let gone = known.iter().filter(|event| !wanted.contains(event));
        gone.filter_map(|event| following.events.remove(event))
            .collect()
    };
    for kept in gone {
        leave(kept).await;
    }
}

#[cfg(test)]
#[path = "context_widgets/tests.rs"]
mod tests;
