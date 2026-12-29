//! Per-frame interception: parse each JSON text frame, decide per `type`
//! whether to forward (possibly rewritten), answer it out-of-band, or drop it,
//! then re-serialize. The proxy never invents a wire format — it speaks the
//! iii worker protocol verbatim.
//!
//! It forwards only the frame types it knows ([`DOWNSTREAM_TYPES`],
//! [`UPSTREAM_TYPES`]) and drops the rest. The engine behind the proxy runs
//! with no RBAC session of its own, so a frame type the proxy has not learned
//! to gate is a frame nothing gates: protocol additions are closed until the
//! proxy learns them. Of the protocol features either side declares, it keeps
//! the ones it enforces end to end ([`SUPPORTED_FEATURES`]). The frame types the
//! iii protocol removed ([`REMOVED_FRAMES`]) are dropped with one `warn` per
//! connection and frame type, naming what replaces each, as the engine does.
//!
//! Observers are gated from both sides:
//!
//! - **Observing.** An `observe` runs the operator's observer registration
//!   hook, then needs the session to be allowed to call both its source and
//!   its target (its own functions are exempt: the ones the engine
//!   acknowledged, see [`Registration`]). `engine::` targets are
//!   refused, and so are sources whose calls carry what the session's
//!   discovery view hides. `engine::observers::list|get` are filtered like the
//!   other discovery functions, and `engine::observers::dispose` reaches only
//!   the observers this connection created.
//! - **Hosting.** The frames a host exchanges about the observers of its
//!   functions (`functionregistered`, `observeradded`, `observerremoved`,
//!   `observerack`, `invocationsobserved`, `localinvocationstats`) are
//!   forwarded for the functions this connection registered, with the session
//!   prefix rewritten both ways. A call through an observer
//!   (`activation.observer_id`) is forwarded only for an observer of a
//!   function this connection hosts; the engine checks the rest.
//! - **Call chains.** The `caller` an SDK asserts on a call or a report is
//!   kept only when it names a call the engine routed to this connection that
//!   is still unanswered, and the proxy then writes it from that call: a
//!   worker cannot claim another worker's call chain.
//!
//! Frames are parsed into [`serde_json::Value`] (not a typed `Message` enum)
//! so unknown fields and unknown frame types survive a rewrite byte-for-byte —
//! the proxy only ever mutates the specific keys it must.
//!
//! The interceptor holds the connection's [`ProxySession`] (derived once at
//! the upgrade) and the [`WorkerConfig`] snapshot captured at the upgrade —
//! tuning changes apply to the *next* connection; an in-flight connection
//! keeps the boundaries it was admitted under (spec: *Hot reload*).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use tokio::sync::{Mutex, mpsc, watch};
use uuid::Uuid;

use crate::config::WorkerConfig;
use crate::engine_overrides::{self, CatalogCache, OverrideOutcome};
use crate::rbac::{self, DEFAULT_NAMESPACE, ProxySession};

/// How long a session that may not register in `default` has to declare its
/// namespace, and how long the registration hooks of the others wait for one
/// to tell. Under the engine's own 5 s: past those the engine files the
/// connection in `default`, and one before 0.28 keeps it there and answers a
/// later declaration of another namespace with success.
const DECLARATION_WINDOW: Duration = Duration::from_secs(4);

/// The most a connection may send, in bytes, before its namespace is declared.
/// The engine's own limit for the same wait.
const MAX_HELD_BYTES: usize = 64 * 1024 * 1024;

/// How long the engine may take to list the observers a `reattach` brought.
const INHERITED_TIMEOUT_MS: u64 = 5_000;

/// How long a frame waits for the engine to answer a registration it depends
/// on.
const REGISTRATION_ANSWER_TIMEOUT: Duration = Duration::from_secs(2);

/// Frames that wait for the connection's namespace, in order: registrations,
/// observes, and the calls of the functions among them.
#[derive(Default)]
struct Held {
    frames: Vec<String>,
    bytes: usize,
    /// The bare ids of the held registrations.
    ids: HashSet<String>,
}

/// What a connection said about itself on `engine::workers::register`, and
/// what the engine answered. The namespace decides which functions are the
/// connection's own, so nothing is taken from a declaration before the
/// engine's answer: one it cannot read changes nothing there.
#[derive(Default)]
struct Declarations {
    /// Forwarded and not answered, by the id the proxy gave each call.
    in_flight: HashMap<Uuid, Declaration>,
    /// The namespace of the first one the engine took. It keeps that one.
    namespace: Option<String>,
    /// The engine acknowledges this connection's registrations
    /// (`functionregistered`): it declared `observe.v1`.
    acknowledged: bool,
    /// A `reattach` waiting for the declaration it goes out with.
    reattach: Option<String>,
    /// A `reattach` went out and the observers it brought are unchecked.
    inherited: bool,
    /// The engine refused a declaration that went out with a `reattach`. It
    /// would still move the observers later, with nobody to check them.
    broken: bool,
}

struct Declaration {
    namespace: String,
    acknowledged: bool,
    /// The worker's own id for the call; `None` when it wants no answer.
    asked: Option<Value>,
}

/// What the pump does before it reads another frame of the worker.
#[derive(Debug, PartialEq)]
pub enum Settled {
    /// Handle these held frames.
    Replay(Vec<String>),
    /// Check what a `reattach` brought ([`Interceptor::refuse_inherited`]).
    Inherited,
    /// Close the connection.
    Close,
}

/// The function a queue worker registers for the engine to queue calls with.
const ENQUEUE_PROVIDER: &str = "engine::queue::enqueue";

/// Worker → engine frame types the proxy forwards (after gating the ones it
/// rewrites). Any other type is dropped.
pub const DOWNSTREAM_TYPES: &[&str] = &[
    "registerfunction",
    "unregisterfunction",
    "invokefunction",
    "invocationresult",
    "observe",
    "unobserve",
    "observerack",
    "invocationsobserved",
    "localinvocationstats",
    "registerservice",
    "reattach",
    "ping",
    "pong",
];

/// Engine → worker frame types the proxy forwards. Any other type is dropped.
pub const UPSTREAM_TYPES: &[&str] = &[
    "workerregistered",
    "registrationrejected",
    "invokefunction",
    "invocationresult",
    "functionregistered",
    "observeradded",
    "observerremoved",
    "observeresult",
    "observerstatechanged",
    "error",
    "ping",
    "pong",
];

/// Protocol features (`features` negotiation) the proxy enforces end to end.
/// They are kept in what the worker declares on `engine::workers::register`
/// and in the engine's `workerregistered`; every other feature is removed.
/// `large-messages.v1` is not among them: the proxy forwards text frames only.
///
/// `local-dispatch.v1` lets the SDK run its own functions in-process once
/// `functionregistered` says `local_dispatch: true`, which the proxy decides
/// per function (see [`Interceptor::on_function_registered`]): an in-process
/// call never reaches the middleware.
pub const SUPPORTED_FEATURES: &[&str] = &[OBSERVE_FEATURE, "observe.v2", "local-dispatch.v1"];

/// The engine answers a connection's registrations (`functionregistered`)
/// once it declared this feature.
const OBSERVE_FEATURE: &str = "observe.v1";

/// The frame types the iii protocol removed (0.25's binding messages), with
/// what replaces each (the engine's `REMOVED_MESSAGES`). A worker that sends
/// one gets one `warn` per connection and frame type, and the frame is
/// dropped. The engine sends none of them, so upstream they are dropped as
/// unknown types.
const REMOVED_FRAMES: [(&str, &str); 5] = [
    (
        "registertriggertype",
        "register an observable function instead (`args_format` for its args, `private: true` \
         for an event source)",
    ),
    (
        "unregistertriggertype",
        "unregister the observable function that replaces the type instead",
    ),
    (
        "registertrigger",
        "observe the function that replaces the type with iii.observe(source, target) instead",
    ),
    ("unregistertrigger", "dispose the observer instead"),
    (
        "triggerregistrationresult",
        "acknowledge observers with `observerack` instead",
    ),
];

/// The engine's observer builtins (`engine::observers::list|get|dispose`).
const OBSERVER_FUNCTIONS_PREFIX: &str = "engine::observers::";

/// Disposes an observer by id: gated to the observers this connection
/// created (the engine lets a caller without a session dispose any).
const DISPOSE_OBSERVER: &str = "engine::observers::dispose";

/// Engine events whose calls list functions, workers or observers: what the
/// discovery overrides filter. Observing one would deliver the engine's
/// unfiltered view, so they are refused as sources.
const UNFILTERED_SOURCES: &[&str] = &[
    "engine::on-functions-changed",
    "engine::on-workers-changed",
    "engine::on-observers-changed",
    // Its calls carry every queued call of a namespace.
    ENQUEUE_PROVIDER,
];

/// `RegistrationRejected.code` for a namespace the session may not declare.
const NAMESPACE_FORBIDDEN: &str = "NAMESPACE_FORBIDDEN";

/// Observe error code for an `observe` frame the engine could not decode.
const INVALID_ARGS: &str = "INVALID_ARGS";

/// How long a call routed through the middleware may run. The SDK default
/// (30 s) would cut the client's longer calls short while the work goes on;
/// the client keeps its own timeout.
const MIDDLEWARE_TIMEOUT_MS: u64 = 610_000;

/// What the downstream→engine pump should do with a frame.
#[derive(Debug, Clone, PartialEq)]
pub enum DownstreamAction {
    /// Forward this (possibly rewritten) text frame to the engine.
    Forward(String),
    /// Answer the downstream worker directly; do **not** touch the engine
    /// (deny synthesis, middleware result).
    ReplyToClient(String),
    /// Send the first frame to the engine, then answer the downstream worker
    /// with the second: a refused `observe`'s `unobserve`, then its refusal
    /// ([`Interceptor::refuse_observe`]).
    ForwardThenReply(String, String),
    /// Send these frames to the engine, in order.
    ForwardAll(Vec<String>),
    /// Silently drop (denied `RegisterFunction` — the engine does the same —
    /// and any frame type the proxy does not forward).
    Drop,
    /// Answer the downstream worker with these frames, then close the
    /// connection (a namespace the session may not declare).
    Close(Vec<String>),
}

/// What the engine→downstream pump should do with a frame.
#[derive(Debug, Clone, PartialEq)]
pub enum UpstreamAction {
    Forward(String),
    /// Forward these frames, in order: an `observeresult`, then the
    /// refusals of the observes under its id that the connection sent after
    /// it ([`Requested::Refused`]).
    ForwardAll(Vec<String>),
    /// Send the first frame to the engine, then forward these: an engine
    /// refusal's `unobserve` (see the `observeresult` arm of
    /// [`Interceptor::handle_upstream`]), then the frames.
    ReplyThenForwardAll(String, Vec<String>),
    /// A frame type the proxy does not forward.
    Drop,
}

/// `(namespace, function_id)`: the key a function lives under in the engine.
type FnKey = (String, String);

/// The observers a connection deals with, from both sides.
#[derive(Default)]
struct ObserverBook {
    /// Observers of the functions this connection hosts, as the engine
    /// announced them (`functionregistered`, `observeradded`,
    /// `observerremoved`): observer id → the observed function. The
    /// connection may call through these.
    hosted: HashMap<String, FnKey>,
    /// The observes this connection sent under each id that have no answer
    /// yet, oldest first. The engine answers a connection's observes one
    /// each, in the order it reads them, and the SDK gives each answer to the
    /// oldest observe under the id with none: a worker that disposes an
    /// observer observes again under its id at once, so an id can have
    /// several. An answer ends its entry, a refusal included: the engine
    /// stores nothing for a refused observe, and the next answer under the id
    /// is the next entry's.
    requested: HashMap<String, VecDeque<Requested>>,
    /// Observers this connection created and the engine accepted.
    created: HashMap<String, Created>,
    /// Observers a `reattach` brought and the proxy had the engine dispose,
    /// until the engine says so. The worker does not hear it: its SDK would
    /// forget an observer that it is about to create again.
    silenced: HashSet<String>,
}

/// An observer of this connection.
struct Created {
    /// Whether its activations carry the `Observed` envelope.
    envelope: bool,
    target: FnKey,
}

/// An `observe` of this connection that has no answer yet.
enum Requested {
    /// Forwarded to the engine.
    Forwarded {
        /// Whether its activations carry the `Observed` envelope.
        envelope: bool,
        target: FnKey,
        /// An `unobserve` of the id followed it to the engine. The engine
        /// reads that `unobserve` after this `observe`, so it disposes the
        /// observer this `observe` creates (or ignores it, for a refused
        /// one): an acceptance makes nothing this connection's.
        unobserved: bool,
    },
    /// Refused by the proxy while an earlier observe under the id waits for
    /// the engine's answer: the refusal, which goes out right after that
    /// answer, so the worker hears the answers in the order it sent the
    /// observes.
    Refused(String),
}

/// A call the engine routed to this connection, until the connection answers
/// it.
struct InboundCall {
    /// The function called, as the engine knows it (prefixed where
    /// applicable).
    function_id: String,
    /// The caller the engine forwarded the call with.
    caller: Option<Value>,
}

impl InboundCall {
    /// The ids of the calls above this one that its caller names.
    fn above(&self) -> impl Iterator<Item = &str> {
        ["/invocation_id", "/parent/invocation_id"]
            .into_iter()
            .filter_map(|at| self.caller.as_ref()?.pointer(at)?.as_str())
    }
}

/// The calls routed to a connection and not answered, by `invocation_id`.
#[derive(Default)]
struct Inbound {
    calls: HashMap<String, InboundCall>,
    /// How many of them are under each call above them.
    above: HashMap<String, usize>,
}

impl Inbound {
    fn insert(&mut self, id: String, call: InboundCall) {
        self.remove(&id);
        for above in call.above() {
            *self.above.entry(above.to_string()).or_default() += 1;
        }
        self.calls.insert(id, call);
    }

    fn remove(&mut self, id: &str) -> Option<InboundCall> {
        let call = self.calls.remove(id)?;
        for above in call.above() {
            if let Some(count) = self.above.get_mut(above) {
                *count -= 1;
                if *count == 0 {
                    self.above.remove(above);
                }
            }
        }
        Some(call)
    }

    /// Whether `id` is one of these calls or one above them: another call
    /// under it would end that one.
    fn holds(&self, id: &str) -> bool {
        self.calls.contains_key(id) || self.above.contains_key(id)
    }
}

/// A function this connection registered.
#[derive(Default)]
struct Registration {
    /// Only its host may call it, and the middleware runs on the control
    /// connection, so this connection's calls to it skip the middleware, and
    /// `functionregistered` keeps offering it `local_dispatch`.
    private: bool,
    /// Where the engine acknowledged it. `None` until then: the id may be
    /// another worker's, and the engine about to say so.
    namespace: Option<String>,
    /// How many times it was sent and not answered yet.
    unanswered: u32,
}

/// Per-connection interceptor state, shared (behind `Arc`) by both pump
/// directions.
pub struct Interceptor {
    /// Control connection — used to invoke the operator's auth/middleware/hook
    /// functions and to drive the discovery cache.
    pub iii: Arc<IIIClient>,
    /// Config snapshot captured at the upgrade (rbac, middleware, leak knob).
    pub config: Arc<WorkerConfig>,
    /// Shared discovery cache (the function catalog) over the control
    /// connection.
    pub catalog: Arc<CatalogCache>,
    /// Boundaries derived for this connection by the auth function.
    pub session: Arc<ProxySession>,
    /// What this connection registered, by engine id (prefixed where
    /// applicable): the own-vs-foreign discriminator for calls and for an
    /// observer's source and target.
    registered: Mutex<HashMap<String, Registration>>,
    /// What it declared on `engine::workers::register`.
    declarations: Mutex<Declarations>,
    /// What waits for that.
    held: Mutex<Held>,
    /// Bumped at each answer of the engine to a registration or a declaration.
    answers: watch::Sender<u64>,
    /// The engine's id for this connection (`workerregistered`).
    connection_id: Mutex<Option<String>>,
    /// When the connection opened, for [`DECLARATION_WINDOW`].
    opened: Instant,
    /// The observers this connection hosts and the ones it created.
    observers: Mutex<ObserverBook>,
    /// Calls the engine routed to this connection that it has not answered,
    /// by `invocation_id`: what a `caller` the worker asserts must name.
    inbound: Mutex<Inbound>,
    /// The removed frame types this connection was warned about.
    warned_removed: Mutex<HashSet<&'static str>>,
    /// Out-of-band channel for synthesized replies (text frames) produced by
    /// spawned work — the middleware path. The downstream→engine pump must not
    /// block on the middleware call: the middleware may invoke a function owned
    /// by *this* connection, whose dispatched result has to flow back through
    /// the same pump (head-of-line deadlock if the pump is parked). So
    /// middleware runs in a spawned task and its result is delivered here,
    /// exactly as the engine spawns it (engine/mod.rs:957).
    reply_tx: mpsc::Sender<String>,
}

impl Interceptor {
    pub fn new(
        iii: Arc<IIIClient>,
        config: Arc<WorkerConfig>,
        catalog: Arc<CatalogCache>,
        session: Arc<ProxySession>,
        reply_tx: mpsc::Sender<String>,
    ) -> Self {
        Self {
            iii,
            config,
            catalog,
            session,
            registered: Mutex::new(HashMap::new()),
            declarations: Mutex::new(Declarations::default()),
            held: Mutex::new(Held::default()),
            answers: watch::Sender::new(0),
            connection_id: Mutex::new(None),
            opened: Instant::now(),
            observers: Mutex::new(ObserverBook::default()),
            inbound: Mutex::new(Inbound::default()),
            warned_removed: Mutex::new(HashSet::new()),
            reply_tx,
        }
    }

    // ----- helpers --------------------------------------------------------

    fn prefix(&self) -> Option<&str> {
        self.session.function_registration_prefix.as_deref()
    }

    /// Apply the session's `{prefix}::` to a bare id (registration path).
    fn apply_prefix(&self, id: &str) -> String {
        match self.prefix() {
            Some(p) => format!("{p}::{id}"),
            None => id.to_string(),
        }
    }

    /// Strip the session's own `{prefix}::` from an id the engine produced
    /// (dispatch / discovery / ack paths). A foreign id is returned unchanged.
    fn strip_prefix(&self, id: &str) -> String {
        match self.prefix() {
            Some(p) => {
                let needle = format!("{p}::");
                id.strip_prefix(&needle).unwrap_or(id).to_string()
            }
            None => id.to_string(),
        }
    }

    /// Strip the session prefix from the string at `key` of an object.
    fn strip_field(&self, v: &mut Value, key: &str) {
        if let Some(id) = v.get(key).and_then(Value::as_str) {
            let stripped = self.strip_prefix(id);
            v[key] = Value::String(stripped);
        }
    }

    /// Whether this connection's own calls of `engine_id`, registered in
    /// `namespace`, may run in-process: always without middleware, which a
    /// local call never reaches, and for a function the connection hosts
    /// privately, whose own calls skip the middleware anyway (the
    /// middleware's forward comes from the control connection, which a
    /// private function refuses).
    async fn local_dispatch(&self, namespace: &str, engine_id: &str) -> bool {
        self.config.middleware_function_id.is_none()
            || self.is_own_private(namespace, engine_id).await
    }

    /// The namespace this connection's own registrations live in: the pin
    /// for a pinned session, else the one it declared and the engine took.
    async fn own_namespace(&self) -> String {
        if let Some(pin) = &self.session.registration_namespace {
            return pin.clone();
        }
        let declared = self.declarations.lock().await.namespace.clone();
        declared.unwrap_or_else(|| DEFAULT_NAMESPACE.to_string())
    }

    /// The `engine::workers::register` frame that fixes a pinned session's
    /// namespace on the engine, with its invocation id. The proxy waits for
    /// its answer before it forwards any frame of the worker's own.
    pub fn pin_declaration(&self) -> Option<(Uuid, String)> {
        // shortcut: the answer says the engine ran the declaration, not which
        // namespace it fixed. An engine that stalls past its grace window (5 s,
        // or III_NAMESPACE_GRACE_MS) files the session in `default` and still
        // answers success, while the proxy treats the pin as the session's own
        // namespace. Read the connection's namespace on the control connection
        // before the first forwarded frame when an operator shortens the grace
        // window or such a stall is seen.
        let pin = self.session.registration_namespace.as_deref()?;
        let id = Uuid::new_v4();
        let frame = json!({
            "type": "invokefunction",
            "invocation_id": id.to_string(),
            "function_id": "engine::workers::register",
            "data": { "namespace": pin },
        });
        Some((id, frame.to_string()))
    }

    /// Resolve a worker-supplied bare `function_id`, reached in `namespace`, to
    /// the id as it exists in the engine registry: a prefixed session's own
    /// registration (`{prefix}::id`) when it registered one in this
    /// namespace, else the canonical (foreign) id. See spec *Prefix
    /// resolution*.
    async fn resolve_target(&self, namespace: &str, function_id: &str) -> String {
        if self.prefix().is_some() && namespace == self.own_namespace().await {
            let candidate = self.apply_prefix(function_id);
            if self.registered.lock().await.contains_key(&candidate) {
                return candidate;
            }
        }
        function_id.to_string()
    }

    /// Is `engine_id`, reached in `namespace`, a function this connection
    /// hosts? Only the engine knows: it acknowledged the registration there.
    /// The same id in another namespace is somebody else's, and so may be an
    /// id this connection asked for and has no answer for yet.
    async fn is_own(&self, namespace: &str, engine_id: &str) -> bool {
        self.registered
            .lock()
            .await
            .get(engine_id)
            .is_some_and(|r| r.namespace.as_deref() == Some(namespace))
    }

    async fn is_own_private(&self, namespace: &str, engine_id: &str) -> bool {
        self.registered
            .lock()
            .await
            .get(engine_id)
            .is_some_and(|r| r.private && r.namespace.as_deref() == Some(namespace))
    }

    /// [`is_own`](Self::is_own), after the engine's answer to a registration
    /// of `engine_id` it has not answered yet: a worker calls or observes a
    /// function right after it registers it.
    async fn becomes_own(&self, namespace: &str, engine_id: &str) -> bool {
        self.answered(engine_id, |r| r.namespace.is_some() || r.unanswered == 0)
            .await;
        self.is_own(namespace, engine_id).await
    }

    /// Waits, for a while, until the registration of `engine_id` is as `ready`
    /// says, or gone. The engine acknowledges nothing to a connection that did
    /// not declare `observe.v1` (an SDK before 0.25), so there is nothing to
    /// wait for there, and such a connection owns nothing here.
    async fn answered(&self, engine_id: &str, ready: impl Fn(&Registration) -> bool) {
        let mut answers = self.answers.subscribe();
        let answered = async {
            loop {
                if self
                    .registered
                    .lock()
                    .await
                    .get(engine_id)
                    .is_none_or(&ready)
                {
                    return;
                }
                {
                    let declarations = self.declarations.lock().await;
                    if !declarations.acknowledged && declarations.in_flight.is_empty() {
                        return;
                    }
                }
                if answers.changed().await.is_err() {
                    return;
                }
            }
        };
        let _ = tokio::time::timeout(REGISTRATION_ANSWER_TIMEOUT, answered).await;
    }

    /// Whether an observer of this connection may run `target`. An
    /// activation runs it on the worker that hosts it and never crosses this
    /// connection, so with a middleware, which would not see it, only a
    /// function of this connection may be one.
    async fn may_be_target(&self, target: &FnKey, own: bool) -> bool {
        own || (self.config.middleware_function_id.is_none()
            && self.allowed(&target.0, &target.1).await)
    }

    /// The engine id of a function this connection registered, named by the
    /// bare `function_id` a host frame carries, in the frame's `namespace`
    /// (absent: the connection's own). `None` for any other function.
    async fn own_engine_id(&self, namespace: Option<&Value>, function_id: &str) -> Option<String> {
        let namespace = match namespace {
            None | Some(Value::Null) => self.own_namespace().await,
            Some(Value::String(ns)) => ns.clone(),
            Some(_) => return None,
        };
        let engine_id = self.apply_prefix(function_id);
        self.is_own(&namespace, &engine_id)
            .await
            .then_some(engine_id)
    }

    /// Access-resolution against the live rbac config + this session, for
    /// `engine_id` reached in `namespace`. The target's registered metadata is
    /// fetched from the catalog **only** when the config has a metadata
    /// filter (a cold cache then fails closed for metadata filters);
    /// wildcard-only configs need no catalog round trip.
    async fn allowed(&self, namespace: &str, engine_id: &str) -> bool {
        let metadata = if self.config.rbac.uses_metadata() {
            self.catalog.metadata_for(namespace, engine_id).await
        } else {
            None
        };
        rbac::access_allowed(
            Some(&self.config.rbac),
            &self.session,
            namespace,
            engine_id,
            metadata.as_ref(),
        )
    }

    async fn call_hook(&self, hook_id: &str, input: Value) -> Option<Value> {
        match self.iii.call(CallRequest::new(hook_id, input)).await {
            Ok(v) if v.is_object() => Some(v),
            other => {
                tracing::warn!(hook = %hook_id, result = ?other, "registration hook denied (threw or returned non-object)");
                None
            }
        }
    }

    /// The `caller` to forward for one a worker asserted on a call or a
    /// report: the context it names, written from the call the engine routed
    /// to this connection under that `invocation_id` (the function as the
    /// engine knows it, and that call's own caller as `parent`). `None` when
    /// no such call is in flight, and the field is removed.
    async fn vouched_caller(&self, asserted: Option<&Value>) -> Option<Value> {
        let invocation_id = asserted?.get("invocation_id")?.as_str()?;
        let inbound = self.inbound.lock().await;
        let call = inbound.calls.get(invocation_id)?;
        let mut caller = json!({
            "function_id": call.function_id,
            "invocation_id": invocation_id,
        });
        if let Some(parent) = call.caller.as_ref().and_then(parent_of) {
            caller["parent"] = parent;
        }
        Some(caller)
    }

    async fn warn_removed_frame(&self, frame: &'static str, replacement: &'static str) {
        if self.warned_removed.lock().await.insert(frame) {
            tracing::warn!(
                message_type = %frame,
                "dropping `{frame}` frames from this worker: the iii protocol has no such message; {replacement}"
            );
        }
    }

    // ----- downstream (worker → engine) ----------------------------------

    pub async fn handle_downstream(&self, text: &str) -> DownstreamAction {
        // Not JSON we can classify: dropped, as the engine drops it.
        let Ok(mut v) = serde_json::from_str::<Value>(text) else {
            tracing::debug!("dropping a downstream frame that is not JSON");
            return DownstreamAction::Drop;
        };
        let Some(ty) = v.get("type").and_then(Value::as_str).map(str::to_string) else {
            tracing::debug!("dropping a downstream frame with no type");
            return DownstreamAction::Drop;
        };

        if let Some((frame, replacement)) = REMOVED_FRAMES.iter().copied().find(|(f, _)| *f == ty) {
            self.warn_removed_frame(frame, replacement).await;
            return DownstreamAction::Drop;
        }
        if !DOWNSTREAM_TYPES.contains(&ty.as_str()) {
            tracing::debug!(frame_type = %ty, "dropping a downstream frame type rbac-proxy does not forward");
            return DownstreamAction::Drop;
        }

        if self.must_wait(&ty, &v).await {
            return self.hold(&ty, &v, text).await;
        }

        match ty.as_str() {
            "registerfunction" => self.on_register_function(v).await,
            "unregisterfunction" => {
                // `id` is a function id; the engine re-prefixes it on
                // unregister via resolve_registration_id, so the proxy must too.
                let Some(id) = v.get("id").and_then(Value::as_str) else {
                    return DownstreamAction::Forward(v.to_string());
                };
                let engine_id = self.apply_prefix(id);
                // After the answer to its registration: one that arrives later
                // would pass for the answer to a next registration of the id.
                self.answered(&engine_id, |r| r.unanswered == 0).await;
                let own = self.own_namespace().await;
                let namespace = match self.registered.lock().await.remove(&engine_id) {
                    Some(Registration {
                        namespace: Some(own),
                        ..
                    }) => own,
                    _ => own,
                };
                v["id"] = Value::String(engine_id.clone());
                self.on_unregistered((namespace, engine_id), v.to_string())
                    .await
            }
            "invokefunction" => self.on_invoke(v).await,
            "invocationresult" => {
                // The answer to a call routed here: its caller stops being
                // one a later frame may name. Correlation is by
                // invocation_id, and the engine takes an answer from any
                // connection, so only the first answer to a call routed here
                // passes. `matched` and `delivered` pass through: the
                // engine evaluates the observers of the call, among the
                // active observers of the function this connection hosts.
                let answered = match v
                    .get("invocation_id")
                    .and_then(Value::as_str)
                    .and_then(|s| Uuid::parse_str(s).ok())
                {
                    // `inbound` has the id as the engine writes it.
                    Some(id) => self.inbound.lock().await.remove(&id.to_string()),
                    None => None,
                };
                if answered.is_none() {
                    tracing::debug!("dropping the answer to a call not routed to this connection");
                    return DownstreamAction::Drop;
                }
                DownstreamAction::Forward(v.to_string())
            }
            "observe" => self.on_observe(v).await,
            "unobserve" => {
                // The engine disposes only an observer this connection owns,
                // and ignores an id it does not hold (a refused observe's).
                // It still answers every observe sent before this frame; an
                // acceptance among those answers is disposed by this frame.
                if let Some(id) = v.get("id").and_then(Value::as_str) {
                    let mut book = self.observers.lock().await;
                    book.created.remove(id);
                    if let Some(queue) = book.requested.get_mut(id) {
                        for requested in queue.iter_mut() {
                            if let Requested::Forwarded { unobserved, .. } = requested {
                                *unobserved = true;
                            }
                        }
                    }
                }
                DownstreamAction::Forward(v.to_string())
            }
            "observerack" => self.on_observer_ack(v).await,
            "invocationsobserved" => self.on_invocations_observed(v).await,
            "localinvocationstats" => self.on_local_invocation_stats(v).await,
            "reattach" => self.on_reattach(text).await,
            // RegisterService is engine-internal: it passes through unchanged.
            _ => DownstreamAction::Forward(v.to_string()),
        }
    }

    async fn on_register_function(&self, mut v: Value) -> DownstreamAction {
        if !self.session.allow_function_registration {
            tracing::warn!("function registration not allowed for this session — dropping");
            return DownstreamAction::Drop;
        }

        let bare_id = v
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        // A fake probe on the engine would tell workers that connect directly
        // that they are behind the proxy.
        if bare_id == SESSION_PROBE_ID {
            tracing::warn!("refusing to register {SESSION_PROBE_ID}: the proxy answers it itself");
            return DownstreamAction::Drop;
        }

        // Hook (bare id), then prefix — matches the engine ordering
        // (engine/mod.rs `Message::RegisterFunction`; the code applies the
        // prefix after the hook).
        if let Some(hook_id) = &self.config.rbac.on_function_registration_function_id {
            let namespace = self.own_namespace().await;
            let mut input = json!({
                "function_id": bare_id,
                "description": v.get("description"),
                "metadata": v.get("metadata"),
                "namespace": namespace,
                "private": is_private(&v),
                "observable": is_observable(&v),
                "context": self.session.context,
            });
            if let Some(schema) = v.get("args_format").filter(|s| !s.is_null()) {
                input["args_format"] = schema.clone();
            }
            match self.call_hook(hook_id, input).await {
                Some(mapped) => apply_function_hook_mapping(&mut v, &mapped),
                None => return DownstreamAction::Drop, // deny = silent drop (engine parity)
            }
        }

        let mapped_bare = v
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or(&bare_id)
            .to_string();
        let engine_id = self.apply_prefix(&mapped_bare);
        // Checked again on the final id: a prefix (`rbac-proxy` + `session`)
        // or a hook mapping could still produce it.
        if engine_id == SESSION_PROBE_ID {
            tracing::warn!("refusing to register {SESSION_PROBE_ID}: the proxy answers it itself");
            return DownstreamAction::Drop;
        }
        // Whoever hosts one of these ids answers for the proxy: it admits
        // clients, or gets the calls and the context of other sessions. In any
        // namespace: the middleware resolves in the one of the call it wraps.
        // The ids are those of the snapshot taken at the upgrade: a reload
        // that makes the proxy call another id closes the session (`proxy.rs`).
        if self.config.called_ids().contains(&Some(engine_id.as_str())) {
            tracing::warn!("refusing to register {engine_id}: the proxy calls it");
            return DownstreamAction::Drop;
        }
        // The engine hands whoever hosts it every queued call of its namespace.
        if engine_id == ENQUEUE_PROVIDER {
            tracing::warn!("refusing to register {engine_id}: the engine calls it");
            return DownstreamAction::Drop;
        }
        {
            // An id this connection hosts stays its own when it registers it
            // again.
            let mut registered = self.registered.lock().await;
            let registration = registered.entry(engine_id.clone()).or_default();
            registration.private = is_private(&v);
            // The engine does not acknowledge an HTTP function.
            if v.get("invocation").is_none_or(Value::is_null) {
                registration.unanswered += 1;
            }
        }
        v["id"] = Value::String(engine_id);
        DownstreamAction::Forward(v.to_string())
    }

    /// `observe`: create an observer of `source` that calls `target`. Gated
    /// like the engine gates a session's observer (the registration hook,
    /// then access to both functions), plus what only the proxy knows: own
    /// registrations resolve to their prefixed ids and are exempt from the
    /// access check, `engine::` targets are refused, and so are sources whose
    /// calls carry what the session's discovery view hides. A refusal is the
    /// engine's answer, `observeresult { state: error }`.
    async fn on_observe(&self, mut v: Value) -> DownstreamAction {
        let Some(id) = v.get("id").and_then(Value::as_str).map(str::to_string) else {
            tracing::debug!("dropping an observe with no string id");
            return DownstreamAction::Drop;
        };
        let (Some(mut source_id), Some(mut target_id)) = (
            v.pointer("/source/function_id")
                .and_then(Value::as_str)
                .map(str::to_string),
            v.pointer("/target/function_id")
                .and_then(Value::as_str)
                .map(str::to_string),
        ) else {
            return self
                .refuse_observe(
                    &id,
                    INVALID_ARGS,
                    "`source.function_id` and `target.function_id` must be strings",
                )
                .await;
        };
        let (Some(source_ns), Some(target_ns)) = (
            requested_namespace(&v["source"]),
            requested_namespace(&v["target"]),
        ) else {
            return self
                .refuse_observe(
                    &id,
                    INVALID_ARGS,
                    "`source.namespace` and `target.namespace` must be strings",
                )
                .await;
        };

        // The hook gets compatible bare IDs plus canonical identities resolved
        // from this connection's actual registrations in each namespace;
        // an object answer may rewrite the registration, anything else denies.
        if let Some(hook_id) = &self.config.rbac.on_observer_registration_function_id {
            let input = self
                .observer_hook_input(&v, &id, &source_id, &source_ns, &target_id, &target_ns)
                .await;
            let Some(answer) = self.call_hook(hook_id, input).await else {
                return self
                    .refuse_observe(
                        &id,
                        "FORBIDDEN",
                        "observer registration denied by the registration hook",
                    )
                    .await;
            };
            if let Some(s) = answer.get("function_id").and_then(Value::as_str) {
                source_id = s.to_string();
            }
            if let Some(s) = answer.get("target_function_id").and_then(Value::as_str) {
                target_id = s.to_string();
            }
            if let Some(args) = answer.get("args") {
                // `null` is no args, which the engine stores as `{}`.
                v["source"]["args"] = if args.is_null() {
                    json!({})
                } else {
                    args.clone()
                };
            }
            if let Some(filters) = answer.get("filters") {
                set_or_remove(&mut v["source"], "filters", filters);
            }
            if let Some(metadata) = answer.get("metadata") {
                set_or_remove(&mut v, "metadata", metadata);
            }
        }

        let source = self.resolve_target(&source_ns, &source_id).await;
        let target = self.resolve_target(&target_ns, &target_id).await;

        // An observer's activations run its target with no session behind
        // them: an engine function would run unrestricted.
        if target.starts_with("engine::") {
            return self
                .refuse_observe(
                    &id,
                    "FORBIDDEN",
                    &format!(
                        "function '{target}' cannot be an observer's target through rbac-proxy"
                    ),
                )
                .await;
        }
        if !observable_through_proxy(&source) {
            return self
                .refuse_observe(
                    &id,
                    "FORBIDDEN",
                    &format!("function '{source}' cannot be observed through rbac-proxy"),
                )
                .await;
        }
        // Observing a function reads every call of it, so it takes what
        // calling it takes, in the namespace each one is reached in.
        let target_key = (target_ns.clone(), target.clone());
        let own_target = self.becomes_own(&target_ns, &target).await;
        for (namespace, engine_id, own) in [
            (
                &source_ns,
                &source,
                self.becomes_own(&source_ns, &source).await,
            ),
            (&target_ns, &target, own_target),
        ] {
            if !own && !self.allowed(namespace, engine_id).await {
                let remediation = rbac::remediation(&self.session, engine_id);
                return self
                    .refuse_observe(
                        &id,
                        "FORBIDDEN",
                        &rbac::forbidden_message(engine_id, remediation),
                    )
                    .await;
            }
        }
        if !self.may_be_target(&target_key, own_target).await {
            return self
                .refuse_observe(
                    &id,
                    "FORBIDDEN",
                    &format!(
                        "function '{target}' cannot be an observer's target here: \
                         the middleware would not see its calls; observe with a function \
                         of your own and call '{target}' from it"
                    ),
                )
                .await;
        }

        v["source"]["function_id"] = Value::String(source);
        v["target"]["function_id"] = Value::String(target);
        let envelope = matches!(v.pointer("/source/deliver"), None | Some(Value::Null))
            || v.pointer("/source/deliver").and_then(Value::as_str) == Some("envelope");
        self.observers
            .lock()
            .await
            .requested
            .entry(id)
            .or_default()
            .push_back(Requested::Forwarded {
                envelope,
                target: target_key,
                unobserved: false,
            });
        DownstreamAction::Forward(v.to_string())
    }

    /// Forwards `frame`, the unregistration of `function`. The id is free from
    /// here on, so the observers of this connection that run it go too, unless
    /// they may run whoever registers it next.
    async fn on_unregistered(&self, function: FnKey, frame: String) -> DownstreamAction {
        let stays = self.may_be_target(&function, false).await;
        let mut frames = vec![frame];
        let mut book = self.observers.lock().await;
        book.hosted.retain(|_, hosted| *hosted != function);
        if !stays {
            book.created.retain(|id, created| {
                let gone = created.target == function;
                if gone {
                    frames.push(unobserve_frame(id));
                }
                !gone
            });
            for (id, queue) in book.requested.iter_mut() {
                for requested in queue.iter_mut() {
                    if let Requested::Forwarded {
                        target, unobserved, ..
                    } = requested
                        && *target == function
                        && !*unobserved
                    {
                        *unobserved = true;
                        frames.push(unobserve_frame(id));
                    }
                }
            }
            if frames.len() > 1 {
                tracing::info!(
                    function_id = %function.1,
                    observers = frames.len() - 1,
                    "disposing the observers whose target this worker unregistered: \
                     only a function of its own may be their target"
                );
            }
        }
        DownstreamAction::ForwardAll(frames)
    }

    /// `reattach`: the engine moves the observers of the worker's previous
    /// connection to this one, and checks them against a session only, which
    /// the proxy's connections do not have. The grants or the middleware may
    /// be others now, so the proxy checks them itself, once the engine moved
    /// them: when it takes this connection's declaration. The frame goes out
    /// with that declaration, so that a worker cannot have the observers
    /// moved without one. The SDKs send it first on a reconnect.
    async fn on_reattach(&self, text: &str) -> DownstreamAction {
        let mut declarations = self.declarations.lock().await;
        if declarations.namespace.is_some() || !declarations.in_flight.is_empty() {
            tracing::debug!("dropping a reattach sent after `engine::workers::register`");
        } else {
            declarations.reattach = Some(text.to_string());
        }
        DownstreamAction::Drop
    }

    /// The `unobserve`s of the observers a `reattach` brought that this
    /// session may not create. One that runs a function of this worker goes
    /// too: nothing is registered yet, and the worker's replay creates it
    /// again. `None` when they cannot be read: the connection must close.
    pub async fn refuse_inherited(&self) -> Option<Vec<String>> {
        let connection = self.connection_id.lock().await.clone()?;
        let mut request = CallRequest::new(
            "engine::observers::list",
            json!({ "worker": connection.as_str() }),
        );
        request.timeout_ms = Some(INHERITED_TIMEOUT_MS);
        let list = match self.iii.call(request).await {
            Ok(list) => list,
            Err(error) => {
                tracing::warn!(%error, "could not read the observers of a reattached worker");
                return None;
            }
        };
        let hooked = self
            .config
            .rbac
            .on_observer_registration_function_id
            .is_some();
        let mut refused = Vec::new();
        let mut silenced = HashSet::new();
        for observer in list.get("observers")?.as_array()? {
            let text = |at: &str| observer.pointer(at).and_then(Value::as_str);
            let (Some(id), Some(source_ns), Some(source), Some(target_ns), Some(target)) = (
                text("/id"),
                text("/namespace"),
                text("/function_id"),
                text("/target/namespace"),
                text("/target/function_id"),
            ) else {
                return None;
            };
            let target = (target_ns.to_string(), target.to_string());
            let own = self.is_own(&target.0, &target.1).await;
            let kept = !hooked
                && !target.1.starts_with("engine::")
                && observable_through_proxy(source)
                && (self.is_own(source_ns, source).await || self.allowed(source_ns, source).await)
                && self.may_be_target(&target, own).await;
            if !kept {
                refused.push(unobserve_frame(id));
                silenced.insert(id.to_string());
            }
        }
        self.observers.lock().await.silenced = silenced;
        self.declarations.lock().await.inherited = false;
        Some(refused)
    }

    async fn observer_hook_input(
        &self,
        v: &Value,
        id: &str,
        source_id: &str,
        source_ns: &str,
        target_id: &str,
        target_ns: &str,
    ) -> Value {
        let args = match v.pointer("/source/args") {
            None | Some(Value::Null) => json!({}),
            Some(args) => args.clone(),
        };
        json!({
            "observer_id": id,
            "function_id": source_id,
            "resolved_function_id": self.resolve_target(source_ns, source_id).await,
            "namespace": source_ns,
            "args": args,
            "filters": non_null(v.pointer("/source/filters")),
            "target_function_id": target_id,
            "resolved_target_function_id": self.resolve_target(target_ns, target_id).await,
            "target_namespace": target_ns,
            "metadata": non_null(v.get("metadata")),
            "context": self.session.context,
        })
    }

    /// The engine's answer to a refused `observe`, `observeresult { state:
    /// error }`: at once, or, while an earlier observe under the id waits for
    /// the engine's answer, right after that answer.
    ///
    /// At once, it follows an `unobserve` of the id to the engine. A
    /// `Reattach` gives this connection the observers of the worker's
    /// previous connection, with no RBAC check: the proxy's connections carry
    /// no session. The worker replays their `observe`s, and a refusal is its
    /// handle's last answer (decision 56), so an observer the session may no
    /// longer have would stay active under the id. The engine ignores an
    /// `unobserve` of an id the connection does not hold, and it reads this
    /// one before anything the worker sends after the refusal.
    async fn refuse_observe(&self, id: &str, code: &str, message: &str) -> DownstreamAction {
        let refusal = observe_refusal(id, code, message);
        let mut book = self.observers.lock().await;
        match book.requested.get_mut(id) {
            Some(queue) => {
                queue.push_back(Requested::Refused(refusal));
                DownstreamAction::Drop
            }
            None => DownstreamAction::ForwardThenReply(unobserve_frame(id), refusal),
        }
    }

    /// `observerack`: a host accepts or rejects an observer of one of its
    /// functions. Only for a function this connection registered.
    async fn on_observer_ack(&self, mut v: Value) -> DownstreamAction {
        let Some(function_id) = v
            .get("function_id")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return DownstreamAction::Drop;
        };
        let Some(engine_id) = self.own_engine_id(v.get("namespace"), &function_id).await else {
            tracing::debug!(function_id = %function_id, "dropping an observerack for a function this connection does not host");
            return DownstreamAction::Drop;
        };
        v["function_id"] = Value::String(engine_id);
        DownstreamAction::Forward(v.to_string())
    }

    /// `invocationsobserved`: the host's reports of its local calls and the
    /// observers they matched. Each item is kept only for a function this
    /// connection registered, under its engine id, with a `caller` the proxy
    /// vouches for: the context the call was made in. The engine evaluates
    /// the observers of the calls it routes, and drops an item for a call it
    /// routed to the connection.
    async fn on_invocations_observed(&self, mut v: Value) -> DownstreamAction {
        let Some(items) = v
            .get_mut("items")
            .and_then(Value::as_array_mut)
            .map(std::mem::take)
        else {
            return DownstreamAction::Drop;
        };
        let mut kept = Vec::with_capacity(items.len());
        for mut item in items {
            let Some(function_id) = item
                .get("function_id")
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                continue;
            };
            let Some(engine_id) = self
                .own_engine_id(item.get("namespace"), &function_id)
                .await
            else {
                tracing::debug!(function_id = %function_id, "dropping a report item for a function this connection does not host");
                continue;
            };
            item["function_id"] = Value::String(engine_id);
            let caller = self.vouched_caller(item.get("caller")).await;
            set_caller(&mut item, caller);
            kept.push(item);
        }
        if kept.is_empty() {
            return DownstreamAction::Drop;
        }
        v["items"] = Value::Array(kept);
        DownstreamAction::Forward(v.to_string())
    }

    /// `localinvocationstats`: the host's counts of its in-process calls and
    /// report drops. Entries are kept for the functions this connection
    /// registered, under their engine ids.
    async fn on_local_invocation_stats(&self, mut v: Value) -> DownstreamAction {
        let mut any = false;
        for key in ["functions", "dropped_reports"] {
            let Some(entries) = v
                .get_mut(key)
                .and_then(Value::as_array_mut)
                .map(std::mem::take)
            else {
                continue;
            };
            let mut kept = Vec::with_capacity(entries.len());
            for mut entry in entries {
                let Some(function_id) = entry
                    .get("function_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                else {
                    continue;
                };
                if let Some(engine_id) = self.own_engine_id(None, &function_id).await {
                    entry["function_id"] = Value::String(engine_id);
                    kept.push(entry);
                }
            }
            any |= !kept.is_empty();
            v[key] = Value::Array(kept);
        }
        if !any {
            return DownstreamAction::Drop;
        }
        DownstreamAction::Forward(v.to_string())
    }

    async fn on_invoke(&self, mut v: Value) -> DownstreamAction {
        let function_id = v
            .get("function_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let inv_id = v
            .get("invocation_id")
            .and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok());

        // "Is this connection behind rbac-proxy?" Answered here, before any
        // gate: it describes the connection, not a function on the engine.
        if function_id == SESSION_PROBE_ID {
            // Not a function on the engine, so no expose rule applies, but an
            // operator can still forbid it like any other.
            if self
                .session
                .forbidden_functions
                .iter()
                .any(|f| f == SESSION_PROBE_ID)
            {
                return self.reply_invoke_error(
                    SESSION_PROBE_ID,
                    inv_id,
                    &v,
                    "FORBIDDEN",
                    &format!(
                        "function '{SESSION_PROBE_ID}' not allowed (remove from rbac.forbidden_functions)"
                    ),
                );
            }
            return self.reply_session_probe(inv_id, &v);
        }

        // The answer to a call routed here is recognised by its id. A call of
        // this worker's own under that id would be one it may answer itself.
        // Under the id of the call that led to it, it would end that call.
        if let Some(id) = inv_id
            && self.inbound.lock().await.holds(&id.to_string())
        {
            return self.reply_invoke_error(
                &function_id,
                inv_id,
                &v,
                "FORBIDDEN",
                "this invocation_id is the one of a call routed to this worker, or of its caller",
            );
        }

        // A call through an observer (`iii.call({ observer, payload })`).
        let observer_call: Option<Option<String>> = v
            .get("activation")
            .filter(|a| !a.is_null())
            .map(|activation| {
                activation
                    .get("observer_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        match observer_call {
            Some(Some(observer_id)) => {
                return self
                    .on_observer_call(v, &observer_id, &function_id, inv_id)
                    .await;
            }
            Some(None) => {
                // Malformed: the engine reads it as absent. It is removed, so
                // the call goes on as an ordinary one without it.
                if let Some(obj) = v.as_object_mut() {
                    obj.remove("activation");
                }
            }
            None => {}
        }

        // The SDK's claim about the call chain, which observers read and
        // filter on: kept only for a call made inside a call routed here.
        // `observe_depth` passes as sent: a lower one only weakens the loop
        // guard for this worker's own calls, as a call from outside any
        // handler does.
        let caller = self.vouched_caller(v.get("caller")).await;
        set_caller(&mut v, caller);

        // The namespace the call is routed in (absent = `default`). A
        // non-string one would fail to decode in the engine, which drops the
        // frame; the proxy drops it too rather than guess.
        let Some(namespace) = requested_namespace(&v) else {
            tracing::debug!(function_id = %function_id, "dropping an invocation whose namespace is not a string");
            return DownstreamAction::Drop;
        };

        // Resolve own-vs-foreign target (engine:: ids are never own; resolve
        // is a no-op for them).
        let target = self.resolve_target(&namespace, &function_id).await;

        // Access resolution (forbidden > scoped grant > allowed > carve-out >
        // expose > deny), in the call's namespace.
        let allowed = self.allowed(&namespace, &target).await;
        // Whose function it is matters for one the session may not call, and
        // for the middleware.
        let own = (!allowed || self.config.middleware_function_id.is_some())
            && self.becomes_own(&namespace, &target).await;
        if !own && !allowed {
            return self.deny_invoke(&function_id, inv_id, &v);
        }

        // The queue provider's own function, which the engine calls for a
        // queued call it has checked. Called directly it queues any function,
        // with no check that this session may call it.
        if target == ENQUEUE_PROVIDER {
            return self.reply_invoke_error(
                &function_id,
                inv_id,
                &v,
                "FORBIDDEN",
                &format!("function '{function_id}' may not be called through rbac-proxy"),
            );
        }

        // An engine:: call reaches the trusted listener as is: queued, it would
        // run later on the queue worker's own connection, as that worker. Only
        // a direct call (no action, or void) goes through. With
        // `rbac.direct_calls_only` that holds for every function.
        if (target.starts_with("engine::") || self.config.rbac.direct_calls_only)
            && !is_direct_call(&v)
        {
            return self.reply_invoke_error(
                &function_id,
                inv_id,
                &v,
                "FORBIDDEN",
                &format!("function '{function_id}' may only be called directly through rbac-proxy"),
            );
        }

        // The engine writes the caller's connection id (`_caller_worker_id`)
        // into object data only, and decodes an array into the function's
        // fields by position. As an array, a declaration would carry a name,
        // a namespace and a connection id nothing here has read.
        if target.starts_with("engine::") && v.get("data").is_some_and(Value::is_array) {
            return self.reply_invoke_error(
                &function_id,
                inv_id,
                &v,
                "FORBIDDEN",
                &format!(
                    "function '{function_id}' takes an object through rbac-proxy, not an array"
                ),
            );
        }

        if target == "engine::workers::register" {
            return self.on_register_worker(v, inv_id).await;
        }

        if target == DISPOSE_OBSERVER {
            return self.on_dispose_observer(v, &function_id, inv_id).await;
        }

        // Other engine:: calls (discovery, whose results are filtered on the
        // way back, carve-out infra and any exposed engine fn): forward
        // unchanged. Middleware never wraps engine:: (engine parity).
        if target.starts_with("engine::") {
            v["function_id"] = Value::String(target);
            return DownstreamAction::Forward(v.to_string());
        }

        // A private function answers its host only, and the middleware runs
        // on the control connection: this connection's own private functions
        // are called directly.
        if own && self.is_own_private(&namespace, &target).await {
            v["function_id"] = Value::String(target);
            return DownstreamAction::Forward(v.to_string());
        }

        // Non-engine, allowed: route through middleware if configured. The
        // call is spawned (not awaited inline) so the pump stays free — see
        // `reply_tx`.
        if let Some(mw_id) = self.config.middleware_function_id.clone() {
            self.spawn_middleware(mw_id, target, namespace, &v);
            return DownstreamAction::Drop;
        }

        // No middleware: forward with the resolved target.
        v["function_id"] = Value::String(target);
        DownstreamAction::Forward(v.to_string())
    }

    /// A call through an observer: the engine runs the observer's stored
    /// target with the payload as given, and checks that the sender hosts
    /// the observed function, that the observer is active, and its policy.
    /// The proxy forwards it only for an observer the engine announced to
    /// this connection as the host of its function; otherwise it answers as
    /// the engine would (`NOT_FUNCTION_OWNER`), or drops a fire-and-forget
    /// call, which the engine drops too. No middleware wraps it: it is the
    /// host delivering a call, as an activation is.
    async fn on_observer_call(
        &self,
        mut v: Value,
        observer_id: &str,
        function_id: &str,
        inv_id: Option<Uuid>,
    ) -> DownstreamAction {
        let hosted = self.observers.lock().await.hosted.contains_key(observer_id);
        if !hosted {
            if inv_id.is_none() {
                tracing::debug!(
                    observer_id,
                    "dropping a call through an observer this connection does not host"
                );
                return DownstreamAction::Drop;
            }
            return self.reply_invoke_error(
                function_id,
                inv_id,
                &v,
                "NOT_FUNCTION_OWNER",
                &format!(
                    "observer {observer_id} observes a function this connection does not host"
                ),
            );
        }
        let caller = self.vouched_caller(v.get("caller")).await;
        set_caller(&mut v, caller);
        DownstreamAction::Forward(v.to_string())
    }

    /// `engine::observers::dispose`, already allowed by `expose_functions`:
    /// forwarded only for an observer this connection created. The engine
    /// lets a caller without a session dispose any observer, and the
    /// proxy's connections have none.
    async fn on_dispose_observer(
        &self,
        v: Value,
        function_id: &str,
        inv_id: Option<Uuid>,
    ) -> DownstreamAction {
        let id = v
            .pointer("/data/id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !self.observers.lock().await.created.contains_key(&id) {
            return self.reply_invoke_error(
                function_id,
                inv_id,
                &v,
                "FORBIDDEN",
                &format!("observer `{id}` can only be disposed by the worker that created it"),
            );
        }
        DownstreamAction::Forward(v.to_string())
    }

    /// `engine::workers::register`, already allowed (it is in the carve-out).
    ///
    /// The namespace a connection declares is an authorization decision: once
    /// the auth function scopes the session to a set of namespaces, declaring
    /// one outside them is refused exactly as the engine refuses it — the
    /// call's `FORBIDDEN` result, a `RegistrationRejected { code:
    /// NAMESPACE_FORBIDDEN }`, then Close, so the worker cannot keep running
    /// (and registering) in `default`. An unscoped session declares freely.
    /// A pinned session may declare its pin only, whatever its grants.
    ///
    /// The worker's `features` are reduced to the ones the proxy enforces
    /// ([`SUPPORTED_FEATURES`]).
    async fn on_register_worker(&self, mut v: Value, inv_id: Option<Uuid>) -> DownstreamAction {
        let declared = v
            .get("data")
            .and_then(|d| d.get("namespace"))
            .and_then(Value::as_str)
            .map(str::to_string);

        if let Some(pin) = &self.session.registration_namespace {
            match declared.as_deref() {
                Some(ns) if ns != pin => return self.namespace_refusal(&v, inv_id, ns, pin),
                // Every declaration that reaches the engine names the pin. The
                // engine runs declarations as spawned calls, and two that
                // disagree could bind the worker-name lease and the functions
                // to different namespaces.
                _ => match v.get_mut("data").and_then(Value::as_object_mut) {
                    Some(data) => {
                        data.insert("namespace".to_string(), Value::String(pin.clone()));
                    }
                    // The proxy's own declaration already fixed the namespace.
                    None => return DownstreamAction::Drop,
                },
            }
        } else if !self.session.namespaces.is_empty() {
            let checked = declared.as_deref().unwrap_or(DEFAULT_NAMESPACE);
            if !self.session.namespaces.contains_key(checked) {
                let mut permitted: Vec<&str> =
                    self.session.namespaces.keys().map(String::as_str).collect();
                permitted.sort_unstable();
                return self.namespace_refusal(&v, inv_id, checked, &permitted.join(", "));
            }
        }

        // Past the window the connection is in `default`, or on its way there.
        if self.waits_for_declaration()
            && self.opened.elapsed() >= DECLARATION_WINDOW
            && (self.session.must_declare_namespace()
                || declared
                    .as_deref()
                    .is_some_and(|ns| ns != DEFAULT_NAMESPACE))
            && self.declarations.lock().await.namespace.is_none()
        {
            tracing::warn!("this session declared its namespace too late; closing the connection");
            return DownstreamAction::Close(Vec::new());
        }

        if let Some(data) = v.get_mut("data").and_then(Value::as_object_mut) {
            retain_supported_features(data);
            // The name carries `rbac-proxy:` and the session prefix: a proxied
            // worker never holds a trusted worker's name, and another
            // prefix's session declaring the same name is another worker, to
            // the engine's one-live-worker-per-name rule and to the
            // replacement of a suspended observer (decision 51). A name the
            // auth function granted in `worker_names` passes as declared.
            if let Some(Value::String(name)) = data.get_mut("name") {
                *name = self.session.proxied_worker_name(name);
            }
        }
        // The proxy waits for the engine's answer, and a `void` call (how the
        // SDKs declare) has none: ask for one. Under an id of its own, so that
        // two declarations under one id cannot pass for each other.
        let id = Uuid::new_v4();
        let declaration = Declaration {
            namespace: declared.unwrap_or_else(|| DEFAULT_NAMESPACE.to_string()),
            acknowledged: v
                .pointer("/data/features")
                .and_then(Value::as_array)
                .is_some_and(|features| features.iter().any(|f| f == OBSERVE_FEATURE)),
            asked: is_awaited_call(&v).then(|| v["invocation_id"].clone()),
        };
        v["invocation_id"] = Value::String(id.to_string());
        if let Some(frame) = v.as_object_mut() {
            frame.remove("action");
        }
        let mut declarations = self.declarations.lock().await;
        declarations.in_flight.insert(id, declaration);
        match declarations.reattach.take() {
            Some(reattach) => {
                declarations.inherited = true;
                DownstreamAction::ForwardAll(vec![reattach, v.to_string()])
            }
            None => DownstreamAction::Forward(v.to_string()),
        }
    }

    /// The engine's answer to a declaration. The worker gets it under its own
    /// id, if it asked for one.
    async fn on_declaration_answer(&self, mut v: Value) -> UpstreamAction {
        let mut declarations = self.declarations.lock().await;
        let Some(declaration) = v
            .get("invocation_id")
            .and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok())
            .and_then(|id| declarations.in_flight.remove(&id))
        else {
            return UpstreamAction::Forward(v.to_string());
        };
        if v.pointer("/result/success") == Some(&Value::Bool(true)) {
            declarations.namespace.get_or_insert(declaration.namespace);
            declarations.acknowledged |= declaration.acknowledged;
        } else {
            let answer = v.get("error").or(v.get("result")).map(Value::to_string);
            tracing::warn!(
                answer = answer.as_deref().unwrap_or("none"),
                "the engine refused what this worker declared on `engine::workers::register`"
            );
            declarations.broken |= declarations.inherited && declarations.namespace.is_none();
        }
        drop(declarations);
        self.answers.send_modify(|n| *n += 1);
        match declaration.asked {
            Some(id) => {
                v["invocation_id"] = id;
                UpstreamAction::Forward(v.to_string())
            }
            None => UpstreamAction::Drop,
        }
    }

    /// Whether what this connection registers waits for a declaration. The
    /// engine files a connection that makes none in `default`, which the
    /// session may not use, or a registration hook decides by the namespace
    /// and must be told the real one.
    fn waits_for_declaration(&self) -> bool {
        let rbac = &self.config.rbac;
        self.session.must_declare_namespace()
            || (self.session.registration_namespace.is_none()
                && (rbac.on_function_registration_function_id.is_some()
                    || rbac.on_observer_registration_function_id.is_some()))
    }

    /// Whether the connection's namespace is known, as far as the proxy must
    /// know it. Past [`DECLARATION_WINDOW`] a session that may use `default`
    /// is there.
    fn is_settled(&self, declarations: &Declarations) -> bool {
        declarations.in_flight.is_empty()
            && declarations.reattach.is_none()
            && !declarations.inherited
            && (declarations.namespace.is_some()
                || !self.waits_for_declaration()
                || (!self.session.must_declare_namespace()
                    && self.opened.elapsed() >= DECLARATION_WINDOW))
    }

    /// Whether a frame waits for the connection's namespace: a registration
    /// or an observe, and a call of a function of this connection.
    async fn must_wait(&self, ty: &str, v: &Value) -> bool {
        match ty {
            "registerfunction" | "unregisterfunction" | "observe" | "unobserve" => {
                !self.is_settled(&*self.declarations.lock().await)
                    || !self.held.lock().await.frames.is_empty()
            }
            "invokefunction" => {
                let Some(id) = v.get("function_id").and_then(Value::as_str) else {
                    return false;
                };
                let held = self.held.lock().await.ids.contains(id);
                held || (!self.declarations.lock().await.in_flight.is_empty()
                    && self
                        .registered
                        .lock()
                        .await
                        .contains_key(&self.apply_prefix(id)))
            }
            _ => false,
        }
    }

    async fn hold(&self, ty: &str, v: &Value, text: &str) -> DownstreamAction {
        let mut held = self.held.lock().await;
        held.bytes += text.len();
        if held.bytes > MAX_HELD_BYTES {
            tracing::warn!("too many frames before a namespace; closing the connection");
            return DownstreamAction::Close(Vec::new());
        }
        if held.frames.is_empty() && self.session.must_declare_namespace() {
            tracing::info!(
                "holding what this session registers until it declares a namespace on \
                 `engine::workers::register`: it may not use `{DEFAULT_NAMESPACE}`"
            );
        }
        if ty == "registerfunction"
            && let Some(id) = v.get("id").and_then(Value::as_str)
        {
            held.ids.insert(id.to_string());
        }
        held.frames.push(text.to_string());
        DownstreamAction::Drop
    }

    /// What the pump must do before it reads another frame of the worker;
    /// pending while there is nothing. Cancel safe.
    pub async fn settled(&self) -> Settled {
        let mut answers = self.answers.subscribe();
        loop {
            {
                let declarations = self.declarations.lock().await;
                if declarations.broken {
                    return Settled::Close;
                }
                if declarations.inherited && declarations.namespace.is_some() {
                    return Settled::Inherited;
                }
                if self.is_settled(&declarations) {
                    let mut held = self.held.lock().await;
                    if !held.frames.is_empty() {
                        return Settled::Replay(std::mem::take(&mut *held).frames);
                    }
                }
            }
            let left = DECLARATION_WINDOW.saturating_sub(self.opened.elapsed());
            tokio::select! {
                changed = answers.changed() => {
                    if changed.is_err() {
                        return std::future::pending().await;
                    }
                }
                () = tokio::time::sleep(left), if !left.is_zero() => {}
            }
        }
    }

    /// Refuse a declaration of `declared` as the engine refuses it: the call's
    /// `FORBIDDEN` result, a `RegistrationRejected { code:
    /// NAMESPACE_FORBIDDEN }`, then Close.
    fn namespace_refusal(
        &self,
        v: &Value,
        inv_id: Option<Uuid>,
        declared: &str,
        permitted: &str,
    ) -> DownstreamAction {
        let mut frames = Vec::new();
        if let Some(id) = inv_id {
            frames.push(
                json!({
                    "type": "invocationresult",
                    "invocation_id": id.to_string(),
                    "function_id": "engine::workers::register",
                    "error": {
                        "code": "FORBIDDEN",
                        "message": format!(
                            "namespace '{declared}' not allowed for this session (permitted: {permitted})"
                        ),
                    },
                })
                .to_string(),
            );
        }
        let mut rejected = json!({
            "type": "registrationrejected",
            "code": NAMESPACE_FORBIDDEN,
            "namespace": declared,
            "owner_worker_id": "",
        });
        if let Some(name) = v
            .get("data")
            .and_then(|d| d.get("name"))
            .and_then(Value::as_str)
        {
            rejected["worker_name"] = Value::String(name.to_string());
        }
        frames.push(rejected.to_string());
        tracing::warn!(namespace = %declared, "namespace not allowed for this session — closing the connection");
        DownstreamAction::Close(frames)
    }

    /// Synthesize the engine's `FORBIDDEN` `InvocationResult` (engine/mod.rs:
    /// 911-937). The engine always replies — even for a `void` action, where
    /// it fabricates an `invocation_id`; the proxy mirrors that.
    fn deny_invoke(&self, function_id: &str, inv_id: Option<Uuid>, v: &Value) -> DownstreamAction {
        let remediation = rbac::remediation(&self.session, function_id);
        self.reply_invoke_error(
            function_id,
            inv_id,
            v,
            "FORBIDDEN",
            &rbac::forbidden_message(function_id, remediation),
        )
    }

    /// The answer to [`SESSION_PROBE_ID`]: this connection is proxied, and
    /// the facts a client needs to judge what the proxy enforces.
    fn reply_session_probe(&self, inv_id: Option<Uuid>, v: &Value) -> DownstreamAction {
        let id = inv_id.unwrap_or_else(Uuid::new_v4);
        let rbac = &self.config.rbac;
        let mut result = json!({
            "type": "invocationresult",
            "invocation_id": id.to_string(),
            "function_id": SESSION_PROBE_ID,
            "result": {
                "proxied": true,
                "session_id": self.session.session_id.to_string(),
                "function_registration_prefix": self.session.function_registration_prefix,
                "worker_names": self.session.worker_names,
                "policy": {
                    "auth_function": rbac.auth_function_id.is_some(),
                    "auth": rbac.auth_mode(),
                    "expose_functions": rbac.expose_functions,
                    "expose_endpoints": rbac.endpoints(),
                },
            },
        });
        if let Some(tp) = v.get("traceparent") {
            result["traceparent"] = tp.clone();
        }
        if let Some(bg) = v.get("baggage") {
            result["baggage"] = bg.clone();
        }
        DownstreamAction::ReplyToClient(result.to_string())
    }

    /// An `InvocationResult { error: { code, message } }` for the caller, with
    /// the engine's conventions: always sent, even for a `void` call (with a
    /// fabricated `invocation_id`), and echoing the trace context.
    fn reply_invoke_error(
        &self,
        function_id: &str,
        inv_id: Option<Uuid>,
        v: &Value,
        code: &str,
        message: &str,
    ) -> DownstreamAction {
        let id = inv_id.unwrap_or_else(Uuid::new_v4);
        let mut result = json!({
            "type": "invocationresult",
            "invocation_id": id.to_string(),
            "function_id": function_id,
            "error": { "code": code, "message": message },
        });
        // Echo trace context, as the engine does.
        if let Some(tp) = v.get("traceparent") {
            result["traceparent"] = tp.clone();
        }
        if let Some(bg) = v.get("baggage") {
            result["baggage"] = bg.clone();
        }
        DownstreamAction::ReplyToClient(result.to_string())
    }

    /// Invoke the middleware on the control connection in a **spawned task**;
    /// its return value becomes the `InvocationResult` for the caller
    /// (engine/mod.rs:940-980), delivered out of band via `reply_tx`. `engine::*`
    /// calls never reach here. Fail closed: an unreachable / erroring middleware
    /// denies the call, it never silently forwards.
    ///
    /// Spawning (rather than awaiting inline) is load-bearing: the middleware
    /// may invoke a function owned by *this* connection (e.g. a prefixed
    /// session calling its own handler), whose dispatched result must flow back
    /// through the downstream→engine pump. Awaiting inline parks that pump and
    /// deadlocks the round trip.
    ///
    /// As in the engine, the middleware is resolved in the caller's namespace
    /// and told that namespace (so it can re-target the same one), and it
    /// receives the call's metadata sidecar.
    fn spawn_middleware(&self, mw_id: String, target: String, namespace: String, v: &Value) {
        let inv_id = v
            .get("invocation_id")
            .and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok())
            .unwrap_or_else(Uuid::new_v4);
        let input = json!({
            "function_id": target,
            "payload": v.get("data").cloned().unwrap_or(Value::Null),
            "action": v.get("action").cloned().unwrap_or(Value::Null),
            "context": self.session.context,
            "namespace": namespace,
        });
        let metadata = v.get("metadata").filter(|m| !m.is_null()).cloned();
        let traceparent = v.get("traceparent").cloned();
        let baggage = v.get("baggage").cloned();
        let iii = self.iii.clone();
        let reply_tx = self.reply_tx.clone();

        tokio::spawn(async move {
            let mut result = json!({
                "type": "invocationresult",
                "invocation_id": inv_id.to_string(),
                "function_id": target,
            });
            let mut request = CallRequest {
                function_id: mw_id,
                payload: input,
                action: None,
                timeout_ms: Some(MIDDLEWARE_TIMEOUT_MS),
            }
            .namespace(namespace);
            if let Some(metadata) = metadata {
                request = request.metadata(metadata);
            }
            match iii.call(request).await {
                Ok(value) => {
                    result["result"] = value;
                }
                Err(e) => {
                    let (code, message) = error_body(&e);
                    result["error"] = json!({ "code": code, "message": message });
                }
            }
            if let Some(tp) = traceparent {
                result["traceparent"] = tp;
            }
            if let Some(bg) = baggage {
                result["baggage"] = bg;
            }
            let _ = reply_tx.send(result.to_string()).await;
        });
    }

    // ----- upstream (engine → worker) ------------------------------------

    pub async fn handle_upstream(&self, text: &str) -> UpstreamAction {
        let Ok(mut v) = serde_json::from_str::<Value>(text) else {
            tracing::debug!("dropping an upstream frame that is not JSON");
            return UpstreamAction::Drop;
        };
        let Some(ty) = v.get("type").and_then(Value::as_str).map(str::to_string) else {
            tracing::debug!("dropping an upstream frame with no type");
            return UpstreamAction::Drop;
        };
        if !UPSTREAM_TYPES.contains(&ty.as_str()) {
            tracing::debug!(frame_type = %ty, "dropping an upstream frame type rbac-proxy does not forward");
            return UpstreamAction::Drop;
        }

        match ty.as_str() {
            // The engine's protocol features, reduced to what the proxy
            // enforces, so the SDK speaks the protocol the proxy can gate.
            "workerregistered" => {
                if let Some(id) = v.get("worker_id").and_then(Value::as_str) {
                    *self.connection_id.lock().await = Some(id.to_string());
                }
                if let Some(obj) = v.as_object_mut() {
                    retain_supported_features(obj);
                }
                UpstreamAction::Forward(v.to_string())
            }
            "registrationrejected" => {
                // A registration the engine refused (a
                // FUNCTION_NAMESPACE_CONFLICT included) is not this
                // connection's: its id stops being own. Strip the prefix so
                // the worker sees the id it sent.
                if let Some(fid) = v
                    .get("function_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                {
                    let mut registered = self.registered.lock().await;
                    if let Some(registration) = registered.get_mut(&fid) {
                        registration.namespace = None;
                        registration.unanswered = registration.unanswered.saturating_sub(1);
                        // One sent after it still has its answer to come.
                        if registration.unanswered == 0 {
                            registered.remove(&fid);
                        }
                    }
                    drop(registered);
                    self.answers.send_modify(|n| *n += 1);
                    v["function_id"] = Value::String(self.strip_prefix(&fid));
                }
                UpstreamAction::Forward(v.to_string())
            }
            "invokefunction" => self.on_dispatch(v).await,
            // Result of a call the worker made: rewrite one of a discovery
            // function; else pass through.
            "invocationresult" => self.on_invocation_result(v).await,
            "functionregistered" => self.on_function_registered(v).await,
            "observeradded" => {
                if let (Some(function_id), Some(observer_id)) = (
                    v.get("function_id").and_then(Value::as_str),
                    v.pointer("/observer/id").and_then(Value::as_str),
                ) {
                    let key = (frame_namespace(&v), function_id.to_string());
                    self.observers
                        .lock()
                        .await
                        .hosted
                        .insert(observer_id.to_string(), key);
                }
                self.strip_field(&mut v, "function_id");
                if let Some(observer) = v.get_mut("observer") {
                    self.strip_field(observer, "target");
                }
                UpstreamAction::Forward(v.to_string())
            }
            "observerremoved" => {
                if let Some(id) = v.get("id").and_then(Value::as_str) {
                    self.observers.lock().await.hosted.remove(id);
                }
                self.strip_field(&mut v, "function_id");
                UpstreamAction::Forward(v.to_string())
            }
            // The engine's answer to this connection's oldest unanswered
            // `observe` under the id. It ends that entry: a refusal is that
            // observe's final answer.
            //
            // A refusal can leave an observer under the id: the replay of an
            // observer a `Reattach` gave this connection, refused because the
            // registration hook rewrote it otherwise for this session
            // (`OBSERVER_ID_CONFLICT`, a different spec), stays active as the
            // earlier session had it. So an `unobserve` of the id goes to the
            // engine first, unless the worker sent one after the observe or
            // another observe of the id waits on its answer.
            "observeresult" => {
                let mut refusals = Vec::new();
                let mut unobserve = None;
                if let Some(id) = v.get("id").and_then(Value::as_str) {
                    let state = v.get("state").and_then(Value::as_str);
                    let ended = matches!(state, Some("error" | "disposed"));
                    let mut book = self.observers.lock().await;
                    // Whatever it says of the id next is about this observe.
                    book.silenced.remove(id);
                    let mut answered = None;
                    let mut waiting = false;
                    if let Some(queue) = book.requested.get_mut(id) {
                        answered = queue.pop_front();
                        while let Some(Requested::Refused(_)) = queue.front() {
                            if let Some(Requested::Refused(refusal)) = queue.pop_front() {
                                refusals.push(refusal);
                            }
                        }
                        waiting = !queue.is_empty();
                        if !waiting {
                            book.requested.remove(id);
                        }
                    }
                    if let Some(Requested::Forwarded {
                        envelope,
                        target,
                        unobserved: false,
                    }) = answered
                    {
                        if !ended {
                            book.created
                                .insert(id.to_string(), Created { envelope, target });
                        } else if state == Some("error") && !waiting {
                            unobserve = Some(unobserve_frame(id));
                        }
                    }
                    if state == Some("disposed") {
                        book.created.remove(id);
                    }
                }
                refusals.insert(0, v.to_string());
                match unobserve {
                    Some(unobserve) => UpstreamAction::ReplyThenForwardAll(unobserve, refusals),
                    None if refusals.len() == 1 => UpstreamAction::Forward(refusals.remove(0)),
                    None => UpstreamAction::ForwardAll(refusals),
                }
            }
            "observerstatechanged" => {
                if v.get("state").and_then(Value::as_str) == Some("disposed")
                    && let Some(id) = v.get("id").and_then(Value::as_str)
                {
                    let mut book = self.observers.lock().await;
                    if book.silenced.remove(id) {
                        return UpstreamAction::Drop;
                    }
                    book.created.remove(id);
                }
                UpstreamAction::Forward(v.to_string())
            }
            _ => UpstreamAction::Forward(v.to_string()),
        }
    }

    /// The engine dispatching a call TO the worker: an ordinary call, an
    /// activation of an observer whose target the worker hosts, or a call
    /// through an observer. Strip the session's own prefix so the worker SDK
    /// finds its local (bare) handler (worker_connections/traits.rs:105-117),
    /// and remember the call until the worker answers it, so a `caller` the
    /// worker asserts can be checked against it.
    async fn on_dispatch(&self, mut v: Value) -> UpstreamAction {
        let engine_id = v
            .get("function_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let (Some(invocation_id), Some(function_id)) = (
            v.get("invocation_id").and_then(Value::as_str),
            engine_id.as_ref(),
        ) {
            self.inbound.lock().await.insert(
                invocation_id.to_string(),
                InboundCall {
                    function_id: function_id.clone(),
                    caller: v.get("caller").filter(|c| c.is_object()).cloned(),
                },
            );
        }

        // iii's delivery to an observer this connection created: its
        // `Observed` envelope names the observed function by its engine id.
        // A call through the same observer carries the host's payload, which
        // goes to the target as the host sent it.
        if let Some(observer_id) = v.pointer("/activation/observer_id").and_then(Value::as_str) {
            let envelope = self
                .observers
                .lock()
                .await
                .created
                .get(observer_id)
                .is_some_and(|created| created.envelope);
            if envelope
                && carries_its_envelope(&v)
                && let Some(data) = v.get_mut("data")
            {
                self.strip_field(data, "function_id");
            }
        }

        if let Some(engine_id) = engine_id {
            v["function_id"] = Value::String(self.strip_prefix(&engine_id));
        }
        UpstreamAction::Forward(v.to_string())
    }

    /// `functionregistered`: the engine's ack of one of this connection's
    /// registrations, with every observer of the function. The observers are
    /// the ones this connection may call through; ids reach the worker
    /// without the session prefix. While middleware is configured,
    /// `local_dispatch` stays `true` only for a function the connection hosts
    /// privately (decision 46): its own calls of any other function run on
    /// the wire, through the middleware.
    async fn on_function_registered(&self, mut v: Value) -> UpstreamAction {
        let mut local_dispatch = false;
        if let Some(engine_id) = v.get("id").and_then(Value::as_str) {
            let key = (frame_namespace(&v), engine_id.to_string());
            if let Some(registration) = self.registered.lock().await.get_mut(engine_id) {
                registration.namespace = Some(key.0.clone());
                registration.unanswered = registration.unanswered.saturating_sub(1);
            }
            self.answers.send_modify(|n| *n += 1);
            local_dispatch = self.local_dispatch(&key.0, engine_id).await;
            let ids: Vec<String> = v
                .get("observers")
                .and_then(Value::as_array)
                .map(|observers| {
                    observers
                        .iter()
                        .filter_map(|o| o.get("id").and_then(Value::as_str).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let mut book = self.observers.lock().await;
            book.hosted.retain(|_, function| *function != key);
            for id in ids {
                book.hosted.insert(id, key.clone());
            }
        }
        self.strip_field(&mut v, "id");
        if let Some(observers) = v.get_mut("observers").and_then(Value::as_array_mut) {
            for observer in observers {
                self.strip_field(observer, "target");
            }
        }
        if !local_dispatch {
            v["local_dispatch"] = Value::Bool(false);
        }
        UpstreamAction::Forward(v.to_string())
    }

    async fn on_invocation_result(&self, mut v: Value) -> UpstreamAction {
        if v.get("function_id").and_then(Value::as_str) == Some("engine::workers::register") {
            return self.on_declaration_answer(v).await;
        }
        // By the function the engine names in every result, not by the id of
        // the call: a worker may use one id for several calls.
        let Some(function_id) = v
            .get("function_id")
            .and_then(Value::as_str)
            .filter(|id| engine_overrides::is_discovery(id))
            .map(str::to_string)
        else {
            return UpstreamAction::Forward(v.to_string());
        };

        // The engine may itself have returned an error (e.g. NOT_FOUND);
        // nothing to filter — pass it through.
        let Some(result) = v.get("result").cloned() else {
            return UpstreamAction::Forward(v.to_string());
        };
        if result.is_null() {
            return UpstreamAction::Forward(v.to_string());
        }

        let own_observers: HashSet<String> = self
            .observers
            .lock()
            .await
            .created
            .keys()
            .cloned()
            .collect();
        match engine_overrides::filter_result(
            &function_id,
            result,
            &self.session,
            &self.config,
            &self.catalog,
            &own_observers,
        )
        .await
        {
            OverrideOutcome::Result(filtered) => {
                v["result"] = filtered;
                if let Some(obj) = v.as_object_mut() {
                    obj.remove("error");
                }
            }
            OverrideOutcome::Error { code, message } => {
                if let Some(obj) = v.as_object_mut() {
                    obj.remove("result");
                    obj.insert(
                        "error".to_string(),
                        json!({ "code": code, "message": message }),
                    );
                }
            }
        }
        UpstreamAction::Forward(v.to_string())
    }
}

/// `unobserve` of `id`, as a worker sends it.
/// The connection-scoped probe a client calls to learn that it is behind
/// rbac-proxy (and what the proxy enforces). Answered by the interceptor for
/// every connection, never forwarded and never registrable through the proxy,
/// so a direct engine connection gets `function_not_found` unless something
/// registered a fake on the engine itself; see the README.
pub const SESSION_PROBE_ID: &str = "rbac-proxy::session";

fn unobserve_frame(id: &str) -> String {
    json!({ "type": "unobserve", "id": id }).to_string()
}

/// The engine's answer to an `observe` it refuses: `observeresult { state:
/// "error", error: { code, message } }`.
fn observe_refusal(id: &str, code: &str, message: &str) -> String {
    tracing::debug!(observer_id = %id, code, message, "refusing observe");
    json!({
        "type": "observeresult",
        "id": id,
        "state": "error",
        "error": { "code": code, "message": message },
    })
    .to_string()
}

/// Whether `engine_id` may be an observer's source through the proxy. The
/// infrastructure carve-out is for calling: the calls of those functions
/// carry other workers' channel keys, logs and registrations. The discovery
/// functions, the observer builtins and the engine events that list
/// functions, workers or observers carry what the discovery overrides filter,
/// and the queue provider's calls carry everybody's queued calls.
fn observable_through_proxy(engine_id: &str) -> bool {
    !(rbac::INFRASTRUCTURE_FUNCTIONS.contains(&engine_id)
        || engine_overrides::is_discovery(engine_id)
        || engine_id.starts_with(OBSERVER_FUNCTIONS_PREFIX)
        || UNFILTERED_SOURCES.contains(&engine_id))
}

/// The namespace a frame names in `namespace`: absent or `null` is
/// `default`; any other non-string is `None` (the engine would fail to decode
/// the frame).
fn requested_namespace(v: &Value) -> Option<String> {
    match v.get("namespace") {
        None | Some(Value::Null) => Some(DEFAULT_NAMESPACE.to_string()),
        Some(Value::String(ns)) => Some(ns.clone()),
        Some(_) => None,
    }
}

/// Whether an activation's `data` is the engine's `Observed` envelope for
/// that activation: the envelope names the activation's `observer_id` and
/// `activation_id`. A call through an observer gets a fresh `activation_id`
/// from the engine, so a host's payload never names it.
fn carries_its_envelope(v: &Value) -> bool {
    let (Some(activation), Some(data)) = (v.get("activation"), v.get("data")) else {
        return false;
    };
    ["observer_id", "activation_id"].into_iter().all(|key| {
        matches!(
            (activation.get(key), data.get(key)),
            (Some(Value::String(a)), Some(Value::String(d))) if a == d
        )
    })
}

/// The `namespace` of an engine frame about a function (`default` when it
/// names none).
fn frame_namespace(v: &Value) -> String {
    v.get("namespace")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_NAMESPACE)
        .to_string()
}

/// `value` unless it is `null` or absent.
fn non_null(value: Option<&Value>) -> Value {
    value
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(Value::Null)
}

/// Set `key` of the object `v` to `value`, or remove it for `null`.
fn set_or_remove(v: &mut Value, key: &str, value: &Value) {
    if let Some(obj) = v.as_object_mut() {
        if value.is_null() {
            obj.remove(key);
        } else {
            obj.insert(key.to_string(), value.clone());
        }
    }
}

/// Set a frame's `caller`, or remove it.
fn set_caller(v: &mut Value, caller: Option<Value>) {
    if let Some(obj) = v.as_object_mut() {
        match caller {
            Some(caller) => {
                obj.insert("caller".to_string(), caller);
            }
            None => {
                obj.remove("caller");
            }
        }
    }
}

/// A caller as the `parent` of another: one level, its own `parent` left
/// out. `None` when it names nothing.
fn parent_of(caller: &Value) -> Option<Value> {
    let mut parent = serde_json::Map::new();
    for key in ["worker_id", "worker_name", "function_id", "invocation_id"] {
        if let Some(value) = caller.get(key).filter(|v| v.is_string()) {
            parent.insert(key.to_string(), value.clone());
        }
    }
    (!parent.is_empty()).then_some(Value::Object(parent))
}

/// Keep only the features the proxy enforces in an object's `features` list
/// ([`SUPPORTED_FEATURES`]), and drop the key when none is left (an absent
/// list reads as "no features" on both sides).
fn retain_supported_features(obj: &mut serde_json::Map<String, Value>) {
    let kept: Vec<Value> = obj
        .get("features")
        .and_then(Value::as_array)
        .map(|features| {
            features
                .iter()
                .filter(|f| f.as_str().is_some_and(|f| SUPPORTED_FEATURES.contains(&f)))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if kept.is_empty() {
        obj.remove("features");
    } else {
        obj.insert("features".to_string(), Value::Array(kept));
    }
}

/// No `action`, or a void one: the call runs now, on the caller's connection.
fn is_direct_call(v: &Value) -> bool {
    match v.get("action") {
        None | Some(Value::Null) => true,
        Some(action) => action.get("type").and_then(Value::as_str) == Some("void"),
    }
}

/// The engine answers this call: it has an `invocation_id` and no `action`.
fn is_awaited_call(v: &Value) -> bool {
    matches!(v.get("action"), None | Some(Value::Null))
        && v.get("invocation_id")
            .and_then(Value::as_str)
            .is_some_and(|s| Uuid::parse_str(s).is_ok())
}

/// A registration's `private` (absent: `false`).
fn is_private(v: &Value) -> bool {
    v.get("private").and_then(Value::as_bool).unwrap_or(false)
}

/// A registration's `observable` (absent: `true`), with a 0.25 SDK's
/// `observe: { allow: false }` read as `false`, as the engine reads it.
fn is_observable(v: &Value) -> bool {
    v.get("observable").and_then(Value::as_bool).unwrap_or(true)
        && v.pointer("/observe/allow") != Some(&Value::Bool(false))
}

/// Set a registration flag, leaving it out at its default as SDKs do.
fn set_flag(v: &mut Value, key: &str, value: bool, default: bool) {
    if let Some(obj) = v.as_object_mut() {
        if value == default {
            obj.remove(key);
        } else {
            obj.insert(key.to_string(), Value::Bool(value));
        }
    }
}

/// Map iii-sdk `Error` to a `{code, message}` for a synthesized error result.
/// A remote function error preserves its code; transport/availability errors
/// surface as a clearly fail-closed code so a broken control plane denies.
fn error_body(e: &Error) -> (String, String) {
    match e {
        Error::Remote { code, message, .. } => (code.clone(), message.clone()),
        Error::Timeout => ("TIMEOUT".to_string(), e.to_string()),
        Error::NotConnected => (
            "MIDDLEWARE_UNAVAILABLE".to_string(),
            "middleware/control connection unavailable".to_string(),
        ),
        _ => ("MIDDLEWARE_ERROR".to_string(), e.to_string()),
    }
}

/// Apply an `on_function_registration` hook's optional `{ function_id?,
/// description?, metadata?, private?, observable?, args_format? }` mapping
/// onto the frame (omitted ⇒ unchanged). Each of `private`, `observable` and
/// `args_format` present replaces the registration's value, the 0.25
/// `observe.allow` included.
fn apply_function_hook_mapping(v: &mut Value, mapped: &Value) {
    if let Some(s) = mapped.get("function_id").and_then(Value::as_str) {
        v["id"] = Value::String(s.to_string());
    }
    if let Some(d) = mapped.get("description") {
        v["description"] = d.clone();
    }
    if let Some(m) = mapped.get("metadata") {
        v["metadata"] = m.clone();
    }
    if let Some(private) = mapped.get("private").and_then(Value::as_bool) {
        set_flag(v, "private", private, false);
    }
    if let Some(observable) = mapped.get("observable").and_then(Value::as_bool) {
        set_flag(v, "observable", observable, true);
        if let Some(descriptor) = v.get_mut("observe").and_then(Value::as_object_mut) {
            descriptor.remove("allow");
        }
    }
    if let Some(schema) = mapped.get("args_format") {
        set_or_remove(v, "args_format", schema);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_overrides::CatalogCache;
    use crate::rbac::{FunctionFilter, RbacConfig};

    fn iii() -> Arc<IIIClient> {
        // A disconnected client is enough for the engine-free interception
        // tests: every path exercised here decides locally and never reaches
        // the control connection (no auth/middleware/hook/discovery calls).
        Arc::new(iii_sdk::register_worker(
            "ws://127.0.0.1:1",
            iii_sdk::InitOptions::default(),
        ))
    }

    fn config_with(rbac: RbacConfig, middleware: Option<&str>) -> Arc<WorkerConfig> {
        Arc::new(WorkerConfig {
            middleware_function_id: middleware.map(str::to_string),
            rbac,
            ..WorkerConfig::default()
        })
    }

    fn expose(patterns: &[&str]) -> RbacConfig {
        RbacConfig {
            expose_functions: patterns
                .iter()
                .map(|p| FunctionFilter::match_pattern(p))
                .collect(),
            ..RbacConfig::default()
        }
    }

    fn session(prefix: Option<&str>) -> Arc<ProxySession> {
        Arc::new(ProxySession {
            function_registration_prefix: prefix.map(str::to_string),
            ..ProxySession::permissive("1.2.3.4".to_string())
        })
    }

    fn interceptor(cfg: Arc<WorkerConfig>, sess: Arc<ProxySession>) -> Interceptor {
        // Keep the receiver alive for the test process so any `reply_tx` send
        // (the middleware path) doesn't error; these tests don't assert on it.
        let (tx, rx) = mpsc::channel::<String>(16);
        Box::leak(Box::new(rx));
        Interceptor::new(iii(), cfg, Arc::new(CatalogCache::new(iii())), sess, tx)
    }

    /// The synthesized reply; a refused observe's goes after an `unobserve`
    /// of its id to the engine.
    fn reply(action: DownstreamAction) -> Value {
        match action {
            DownstreamAction::ReplyToClient(text) => serde_json::from_str(&text).unwrap(),
            DownstreamAction::ForwardThenReply(out, text) => {
                let reply: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(reply["type"], "observeresult");
                assert_eq!(
                    serde_json::from_str::<Value>(&out).unwrap(),
                    json!({ "type": "unobserve", "id": reply["id"] })
                );
                reply
            }
            other => panic!("expected a synthesized reply, got {other:?}"),
        }
    }

    fn forwarded(action: DownstreamAction) -> Value {
        let DownstreamAction::Forward(text) = action else {
            panic!("expected a forward, got {action:?}");
        };
        serde_json::from_str(&text).unwrap()
    }

    fn forwarded_up(action: UpstreamAction) -> Value {
        let UpstreamAction::Forward(text) = action else {
            panic!("expected a forward, got {action:?}");
        };
        serde_json::from_str(&text).unwrap()
    }

    /// Registers `frame` and has the engine acknowledge it.
    async fn register_frame(i: &Interceptor, frame: Value) -> Value {
        let sent = forwarded(i.handle_downstream(&frame.to_string()).await);
        acknowledge(i, &sent["id"], &i.own_namespace().await).await;
        sent
    }

    async fn register(i: &Interceptor, id: &str) {
        register_frame(i, json!({ "type": "registerfunction", "id": id })).await;
    }

    async fn acknowledge(i: &Interceptor, engine_id: &Value, namespace: &str) {
        let ack = json!({
            "type": "functionregistered",
            "id": engine_id,
            "namespace": namespace,
            "revision": 1,
            "local_dispatch": false,
            "observers": []
        });
        i.handle_upstream(&ack.to_string()).await;
    }

    /// Declares `namespace` and has the engine take it.
    async fn declare(i: &Interceptor, namespace: Option<&str>) {
        let sent = forwarded(i.handle_downstream(&register_worker_frame(namespace)).await);
        let taken = declaration_answer(
            &sent["invocation_id"],
            json!({ "result": { "success": true } }),
        );
        forwarded_up(i.handle_upstream(&taken).await);
    }

    #[tokio::test]
    async fn observer_hook_resolves_only_actual_registrations_in_their_namespace() {
        let i = interceptor(config_with(expose(&[]), None), session(Some("laptop")));
        register(&i, "echo::event").await;
        register(&i, "echo::received").await;
        let v = json!({"source":{"args":{}}});
        let own = i
            .observer_hook_input(
                &v,
                "watch",
                "echo::event",
                "default",
                "echo::received",
                "default",
            )
            .await;
        assert_eq!(own["function_id"], "echo::event");
        assert_eq!(own["resolved_function_id"], "laptop::echo::event");
        assert_eq!(own["resolved_target_function_id"], "laptop::echo::received");
        let foreign = i
            .observer_hook_input(
                &v,
                "watch",
                "echo::event",
                "foreign",
                "echo::received",
                "foreign",
            )
            .await;
        assert_eq!(foreign["resolved_function_id"], "echo::event");
        assert_eq!(foreign["resolved_target_function_id"], "echo::received");
        let collision = i
            .observer_hook_input(
                &v,
                "watch",
                "hub::event",
                "default",
                "echo::received",
                "default",
            )
            .await;
        assert_eq!(collision["resolved_function_id"], "hub::event");
    }

    #[tokio::test]
    async fn denied_invoke_synthesizes_forbidden_with_echoed_id() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let frame = json!({
            "type": "invokefunction",
            "invocation_id": "11111111-1111-1111-1111-111111111111",
            "function_id": "secret::do",
            "data": {}
        });
        let r = reply(i.handle_downstream(&frame.to_string()).await);
        assert_eq!(r["type"], "invocationresult");
        assert_eq!(r["invocation_id"], "11111111-1111-1111-1111-111111111111");
        assert_eq!(r["function_id"], "secret::do");
        assert_eq!(r["error"]["code"], "FORBIDDEN");
        assert_eq!(
            r["error"]["message"],
            "function 'secret::do' not allowed (add to rbac.expose_functions)"
        );
    }

    #[tokio::test]
    async fn queued_engine_call_is_refused() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let frame = json!({
            "type": "invokefunction",
            "invocation_id": "22222222-2222-2222-2222-222222222222",
            "function_id": "engine::workers::register",
            "data": { "name": "browser:x", "runtime": "browser" },
            "action": { "type": "enqueue", "queue": "default" }
        });
        let r = reply(i.handle_downstream(&frame.to_string()).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
    }

    /// Exposed or granted by name, in any namespace, waited for or not.
    #[tokio::test]
    async fn the_queue_provider_cannot_be_called_directly() {
        for (rules, sess) in [
            (expose(&["*"]), session(None)),
            (expose(&["engine::*"]), session(Some("tenant1"))),
            (
                expose(&[]),
                scoped(None, &[("orders", &["engine::queue::enqueue"])]),
            ),
        ] {
            let i = interceptor(config_with(rules, None), sess);
            for namespace in ["default", "orders"] {
                for action in [Value::Null, json!({ "type": "void" })] {
                    let frame = json!({
                        "type": "invokefunction",
                        "invocation_id": "22222222-2222-2222-2222-222222222222",
                        "function_id": "engine::queue::enqueue",
                        "namespace": namespace,
                        "data": {},
                        "action": action
                    });
                    let r = reply(i.handle_downstream(&frame.to_string()).await);
                    assert_eq!(r["error"]["code"], "FORBIDDEN");
                }
            }
        }
        // The queue's read functions stay as exposed.
        let i = interceptor(config_with(expose(&["engine::*"]), None), session(None));
        forwarded(
            i.handle_downstream(&invoke("engine::queue::list_topics"))
                .await,
        );
    }

    #[tokio::test]
    async fn direct_calls_only_refuses_a_queued_call_of_any_function() {
        let call = |action: Value| {
            json!({
                "type": "invokefunction",
                "invocation_id": "22222222-2222-2222-2222-222222222222",
                "function_id": "api::run",
                "data": {},
                "action": action
            })
            .to_string()
        };
        let queued = call(json!({ "type": "enqueue", "queue": "default" }));

        // Off, as before: the call goes out with its action.
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let o = forwarded(i.handle_downstream(&queued).await);
        assert_eq!(o["action"]["type"], "enqueue");

        // On, also before a middleware is asked.
        for middleware in [None, Some("my-project::middleware")] {
            let rbac = RbacConfig {
                direct_calls_only: true,
                ..expose(&["api::*"])
            };
            let i = interceptor(config_with(rbac, middleware), session(None));
            let r = reply(i.handle_downstream(&queued).await);
            assert_eq!(r["error"]["code"], "FORBIDDEN");
            assert_eq!(
                r["error"]["message"],
                "function 'api::run' may only be called directly through rbac-proxy"
            );
        }

        // A direct call and a void one still go out.
        let rbac = RbacConfig {
            direct_calls_only: true,
            ..expose(&["api::*"])
        };
        let i = interceptor(config_with(rbac, None), session(None));
        for action in [Value::Null, json!({ "type": "void" })] {
            forwarded(i.handle_downstream(&call(action)).await);
        }
    }

    /// Whatever the session, and whether or not the call waits for an answer.
    #[tokio::test]
    async fn an_engine_call_with_array_data_is_refused() {
        for sess in [
            session(None),
            session(Some("tenant1")),
            scoped(None, &[("default", &[])]),
            pinned("laptop", &[]),
        ] {
            let i = interceptor(config_with(expose(&["*"]), None), sess);
            for function_id in [
                "engine::workers::register",
                "engine::channels::create",
                "engine::functions::list",
            ] {
                for action in [Value::Null, json!({ "type": "void" })] {
                    let frame = json!({
                        "type": "invokefunction",
                        "invocation_id": "22222222-2222-2222-2222-222222222222",
                        "function_id": function_id,
                        "data": [],
                        "action": action
                    });
                    let r = reply(i.handle_downstream(&frame.to_string()).await);
                    assert_eq!(r["error"]["code"], "FORBIDDEN");
                    assert_eq!(
                        r["error"]["message"],
                        format!(
                            "function '{function_id}' takes an object through rbac-proxy, not an array"
                        )
                    );
                }
            }
        }
    }

    /// What a worker's own function takes is between it and its callers.
    #[tokio::test]
    async fn a_worker_function_still_takes_an_array() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let frame = json!({
            "type": "invokefunction",
            "invocation_id": "22222222-2222-2222-2222-222222222222",
            "function_id": "api::sum",
            "data": [1, 2]
        });
        let o = forwarded(i.handle_downstream(&frame.to_string()).await);
        assert_eq!(o["data"], json!([1, 2]));
    }

    /// Two sessions without a prefix declaring one name are two workers to
    /// the engine: neither shuts the other out, nor takes its suspended
    /// observers (decision 51).
    #[tokio::test]
    async fn declared_worker_name_is_prefixed_and_unprefixed_sessions_are_apart() {
        let frame = json!({
            "type": "invokefunction",
            "function_id": "engine::workers::register",
            "data": { "name": "queue", "runtime": "browser" },
            "action": { "type": "void" }
        })
        .to_string();
        let mut names = Vec::new();
        for _ in 0..2 {
            let sess = session(None);
            let i = interceptor(config_with(expose(&["api::*"]), None), sess.clone());
            let v = forwarded(i.handle_downstream(&frame).await);
            assert_eq!(
                v["data"]["name"],
                format!("rbac-proxy:{}:queue", sess.session_id)
            );
            names.push(v["data"]["name"].clone());
        }
        assert_ne!(names[0], names[1]);
    }

    /// A name the auth function granted reaches the engine as declared, so
    /// a supervisor that waits for the worker by name (compose) sees it.
    #[tokio::test]
    async fn a_granted_worker_name_is_forwarded_unchanged() {
        let frame = json!({
            "type": "invokefunction",
            "function_id": "engine::workers::register",
            "data": { "name": "mcp-forwarded", "runtime": "rust" },
            "action": { "type": "void" }
        })
        .to_string();
        for prefix in [None, Some("tenant1")] {
            let sess = Arc::new(ProxySession {
                worker_names: vec!["mcp-forwarded".to_string()],
                ..(*session(prefix)).clone()
            });
            let id = sess.session_id;
            let i = interceptor(config_with(expose(&["api::*"]), None), sess);
            let v = forwarded(i.handle_downstream(&frame).await);
            assert_eq!(v["data"]["name"], "mcp-forwarded");
            // One live holder at a time: this session's connection ends.
            rbac::release_worker_names(id);
        }
    }

    #[tokio::test]
    async fn an_ungranted_worker_name_is_pinned_even_with_other_grants() {
        let frame = json!({
            "type": "invokefunction",
            "function_id": "engine::workers::register",
            "data": { "name": "queue", "runtime": "rust" },
            "action": { "type": "void" }
        })
        .to_string();
        let sess = Arc::new(ProxySession {
            worker_names: vec!["mcp".to_string()],
            ..(*session(None)).clone()
        });
        let i = interceptor(config_with(expose(&["api::*"]), None), sess.clone());
        let v = forwarded(i.handle_downstream(&frame).await);
        assert_eq!(
            v["data"]["name"],
            format!("rbac-proxy:{}:queue", sess.session_id)
        );
    }

    /// Decision 51 replaces a suspended observer from a connection under the
    /// same worker name and namespace, so sessions under different prefixes
    /// declaring one name must reach the engine as different workers.
    #[tokio::test]
    async fn declared_worker_name_carries_the_session_prefix() {
        let frame = json!({
            "type": "invokefunction",
            "function_id": "engine::workers::register",
            "data": { "name": "queue", "runtime": "node" },
            "action": { "type": "void" }
        })
        .to_string();
        let mut names = Vec::new();
        for prefix in ["tenant1", "tenant2"] {
            let i = interceptor(
                config_with(expose(&["api::*"]), None),
                session(Some(prefix)),
            );
            let v = forwarded(i.handle_downstream(&frame).await);
            names.push(v["data"]["name"].clone());
        }
        assert_eq!(
            names,
            vec![
                json!("rbac-proxy:tenant1::queue"),
                json!("rbac-proxy:tenant2::queue")
            ]
        );
    }

    #[tokio::test]
    async fn void_worker_registration_still_goes_through() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let frame = json!({
            "type": "invokefunction",
            "function_id": "engine::workers::register",
            "data": { "name": "browser:x", "runtime": "browser" },
            "action": { "type": "void" }
        });
        forwarded(i.handle_downstream(&frame.to_string()).await);
    }

    #[tokio::test]
    async fn denied_void_invoke_fabricates_invocation_id() {
        let i = interceptor(config_with(expose(&[]), None), session(None));
        let frame = json!({
            "type": "invokefunction",
            "invocation_id": null,
            "function_id": "secret::do",
            "data": {},
            "action": { "type": "void" }
        });
        let r = reply(i.handle_downstream(&frame.to_string()).await);
        // A real (non-null) UUID was fabricated.
        assert!(Uuid::parse_str(r["invocation_id"].as_str().unwrap()).is_ok());
        assert_eq!(r["error"]["code"], "FORBIDDEN");
    }

    // ----- secrets: storing a credential without being able to read one -----
    //
    // An MCP gateway stores credentials with secrets::set and must never hand
    // a value back with secrets::resolve. The allow list does that; these are
    // the configurations an operator is likely to write.

    fn invoke(function_id: &str) -> String {
        json!({
            "type": "invokefunction",
            "invocation_id": "44444444-4444-4444-4444-444444444444",
            "function_id": function_id,
            "data": { "name": "K" }
        })
        .to_string()
    }

    async fn outcome(i: &Interceptor, function_id: &str) -> Result<(), String> {
        match i.handle_downstream(&invoke(function_id)).await {
            DownstreamAction::Forward(_) => Ok(()),
            other => {
                let r = reply(other);
                Err(r["error"]["code"].as_str().unwrap_or_default().to_string())
            }
        }
    }

    #[tokio::test]
    async fn secrets_resolve_is_refused_when_not_listed() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        assert_eq!(
            outcome(&i, "secrets::resolve").await,
            Err("FORBIDDEN".into())
        );
        assert_eq!(outcome(&i, "secrets::set").await, Err("FORBIDDEN".into()));
    }

    #[tokio::test]
    async fn listing_secrets_set_alone_allows_storing_but_not_reading() {
        let i = interceptor(
            config_with(expose(&["api::*", "secrets::set"]), None),
            session(None),
        );
        assert_eq!(outcome(&i, "secrets::set").await, Ok(()));
        assert_eq!(
            outcome(&i, "secrets::resolve").await,
            Err("FORBIDDEN".into())
        );
        assert_eq!(
            outcome(&i, "secrets::compare-and-set").await,
            Err("FORBIDDEN".into())
        );
    }

    #[tokio::test]
    async fn a_secrets_wildcard_exposes_resolve_too() {
        // The trap to document: secrets::* includes secrets::resolve.
        let i = interceptor(config_with(expose(&["secrets::*"]), None), session(None));
        assert_eq!(outcome(&i, "secrets::resolve").await, Ok(()));
    }

    #[tokio::test]
    async fn the_auth_function_can_forbid_resolve_under_a_star_expose() {
        let mut s = ProxySession::permissive("ip".to_string());
        s.forbidden_functions = vec!["secrets::resolve".to_string()];
        let i = interceptor(config_with(expose(&["*"]), None), Arc::new(s));
        assert_eq!(outcome(&i, "secrets::set").await, Ok(()));
        assert_eq!(
            outcome(&i, "secrets::resolve").await,
            Err("FORBIDDEN".into())
        );
    }

    #[tokio::test]
    async fn a_star_expose_alone_allows_resolve() {
        let i = interceptor(config_with(expose(&["*"]), None), session(None));
        assert_eq!(outcome(&i, "secrets::resolve").await, Ok(()));
    }

    #[tokio::test]
    async fn forbidden_remediation_for_explicitly_forbidden() {
        let mut s = ProxySession::permissive("ip".to_string());
        s.forbidden_functions = vec!["api::danger".to_string()];
        let i = interceptor(config_with(expose(&["api::*"]), None), Arc::new(s));
        let frame = json!({"type":"invokefunction","invocation_id":"11111111-1111-1111-1111-111111111111","function_id":"api::danger","data":{}});
        let r = reply(i.handle_downstream(&frame.to_string()).await);
        assert_eq!(
            r["error"]["message"],
            "function 'api::danger' not allowed (remove from rbac.forbidden_functions)"
        );
    }

    #[tokio::test]
    async fn allowed_invoke_forwards_unchanged_without_prefix() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let frame = json!({"type":"invokefunction","invocation_id":"11111111-1111-1111-1111-111111111111","function_id":"api::users::list","data":{"q":1}});
        let o = forwarded(i.handle_downstream(&frame.to_string()).await);
        assert_eq!(o["function_id"], "api::users::list");
        assert_eq!(o["data"]["q"], 1);
    }

    #[tokio::test]
    async fn register_function_applies_prefix_and_tracks_own_id() {
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        let frame = json!({"type":"registerfunction","id":"foo","request_format":null,"response_format":null});
        let o = register_frame(&i, frame).await;
        assert_eq!(o["id"], "tenant1::foo");
        assert!(i.is_own("default", "tenant1::foo").await);
        assert!(!i.is_own("orders", "tenant1::foo").await);
    }

    #[tokio::test]
    async fn register_function_forwards_the_v2_options() {
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        let frame = json!({
            "type": "registerfunction",
            "id": "cron::on-tick",
            "args_format": { "type": "object", "required": ["expression"] },
            "private": true
        });
        let o = register_frame(&i, frame.clone()).await;
        assert_eq!(o["id"], "tenant1::cron::on-tick");
        assert_eq!(o["private"], true);
        assert_eq!(o["args_format"], frame["args_format"]);
        assert!(i.is_own_private("default", "tenant1::cron::on-tick").await);

        // Registered again without `private`: no longer one of them.
        register(&i, "cron::on-tick").await;
        assert!(i.is_own("default", "tenant1::cron::on-tick").await);
        assert!(!i.is_own_private("default", "tenant1::cron::on-tick").await);

        let not_observable =
            json!({ "type": "registerfunction", "id": "vault::read", "observable": false });
        let o = forwarded(i.handle_downstream(&not_observable.to_string()).await);
        assert_eq!(o["observable"], false);
    }

    #[test]
    fn a_registration_hook_answer_replaces_the_v2_options() {
        let mut frame = json!({
            "type": "registerfunction",
            "id": "w::source",
            "args_format": { "type": "object" },
            "observe": { "delivery": "auto", "allow": false }
        });
        assert!(!is_observable(&frame));
        apply_function_hook_mapping(
            &mut frame,
            &json!({ "private": true, "observable": true, "args_format": null }),
        );
        assert_eq!(frame["private"], true);
        assert!(frame.get("observable").is_none(), "true is the default");
        assert_eq!(frame["observe"], json!({ "delivery": "auto" }));
        assert!(frame.get("args_format").is_none());
        assert!(is_private(&frame) && is_observable(&frame));

        apply_function_hook_mapping(
            &mut frame,
            &json!({ "private": false, "observable": false }),
        );
        assert!(frame.get("private").is_none());
        assert_eq!(frame["observable"], false);
    }

    #[tokio::test]
    async fn prefixed_session_self_invokes_own_bare_function() {
        // Register `foo` (stored tenant1::foo), then invoke bare `foo`.
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        register(&i, "foo").await;

        let inv = json!({"type":"invokefunction","invocation_id":"11111111-1111-1111-1111-111111111111","function_id":"foo","data":{}});
        let o = forwarded(i.handle_downstream(&inv.to_string()).await);
        // Resolved to the engine id.
        assert_eq!(o["function_id"], "tenant1::foo");
    }

    #[tokio::test]
    async fn own_private_functions_skip_the_middleware() {
        let i = interceptor(
            config_with(expose(&[]), Some("p::mw")),
            session(Some("tenant1")),
        );
        let private = json!({ "type": "registerfunction", "id": "source", "private": true });
        register_frame(&i, private).await;
        register(&i, "plain").await;

        let call = |id: &str| {
            json!({
                "type": "invokefunction",
                "invocation_id": "11111111-1111-1111-1111-111111111111",
                "function_id": id,
                "data": {}
            })
            .to_string()
        };
        let o = forwarded(i.handle_downstream(&call("source")).await);
        assert_eq!(o["function_id"], "tenant1::source");
        // An ordinary own function goes through the middleware (spawned).
        assert_eq!(
            i.handle_downstream(&call("plain")).await,
            DownstreamAction::Drop
        );
    }

    #[tokio::test]
    async fn foreign_invoke_matches_expose_unprefixed() {
        let i = interceptor(
            config_with(expose(&["api::*"]), None),
            session(Some("tenant1")),
        );
        let inv = json!({"type":"invokefunction","invocation_id":"11111111-1111-1111-1111-111111111111","function_id":"api::users::list","data":{}});
        let o = forwarded(i.handle_downstream(&inv.to_string()).await);
        assert_eq!(o["function_id"], "api::users::list");
    }

    #[tokio::test]
    async fn register_function_denied_when_disallowed() {
        let mut s = ProxySession::permissive("ip".to_string());
        s.allow_function_registration = false;
        let i = interceptor(config_with(expose(&[]), None), Arc::new(s));
        let frame = json!({"type":"registerfunction","id":"foo","request_format":null,"response_format":null});
        assert_eq!(
            i.handle_downstream(&frame.to_string()).await,
            DownstreamAction::Drop
        );
    }

    #[tokio::test]
    async fn a_rejected_registration_stops_being_own() {
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        register(&i, "foo").await;
        let rejected = json!({
            "type": "registrationrejected",
            "code": "FUNCTION_NAMESPACE_CONFLICT",
            "namespace": "default",
            "function_id": "tenant1::foo",
            "owner_worker_id": "7c1e0b52-93d4-4f0e-8a3b-6d2f1c9e4a70"
        });
        let o = forwarded_up(i.handle_upstream(&rejected.to_string()).await);
        assert_eq!(o["function_id"], "foo");

        let inv = json!({"type":"invokefunction","invocation_id":"11111111-1111-1111-1111-111111111111","function_id":"tenant1::foo","data":{}});
        let r = reply(i.handle_downstream(&inv.to_string()).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
    }

    #[tokio::test]
    async fn upstream_dispatch_strips_prefix() {
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        let frame = json!({"type":"invokefunction","invocation_id":"22222222-2222-2222-2222-222222222222","function_id":"tenant1::foo","data":{}});
        let o = forwarded_up(i.handle_upstream(&frame.to_string()).await);
        assert_eq!(o["function_id"], "foo");
    }

    #[tokio::test]
    async fn unknown_frame_types_are_dropped_both_ways() {
        let i = interceptor(config_with(expose(&[]), None), session(None));
        let frame = json!({"type":"ping"});
        assert_eq!(
            i.handle_downstream(&frame.to_string()).await,
            DownstreamAction::Forward(frame.to_string())
        );
        let future = json!({"type":"somefutureframe","x":1});
        assert_eq!(
            i.handle_downstream(&future.to_string()).await,
            DownstreamAction::Drop
        );
        assert_eq!(
            i.handle_upstream(&future.to_string()).await,
            UpstreamAction::Drop
        );
        for text in ["not json", "{\"no_type\":1}", "[1,2]"] {
            assert_eq!(i.handle_downstream(text).await, DownstreamAction::Drop);
            assert_eq!(i.handle_upstream(text).await, UpstreamAction::Drop);
        }
    }

    #[tokio::test]
    async fn removed_frames_are_dropped_with_one_warning_each() {
        let i = interceptor(config_with(expose(&["*"]), None), session(None));
        for _ in 0..2 {
            for (frame_type, _) in REMOVED_FRAMES {
                let frame = json!({ "type": frame_type, "id": "t1", "function_id": "api::run" });
                assert_eq!(
                    i.handle_downstream(&frame.to_string()).await,
                    DownstreamAction::Drop,
                    "{frame_type} must not reach the engine"
                );
                assert_eq!(
                    i.handle_upstream(&frame.to_string()).await,
                    UpstreamAction::Drop,
                    "{frame_type} must not reach the worker"
                );
            }
        }
        // One warning per frame type on this connection, however many came.
        assert_eq!(i.warned_removed.lock().await.len(), REMOVED_FRAMES.len());
    }

    #[tokio::test]
    async fn carve_out_channel_create_forwarded_even_with_empty_expose() {
        let i = interceptor(config_with(expose(&[]), Some("p::mw")), session(None));
        let frame = json!({"type":"invokefunction","invocation_id":"33333333-3333-3333-3333-333333333333","function_id":"engine::channels::create","data":{}});
        // Carve-out: allowed; engine:: bypasses middleware → forwarded, not
        // routed to middleware.
        let o = forwarded(i.handle_downstream(&frame.to_string()).await);
        assert_eq!(o["function_id"], "engine::channels::create");
    }

    // ----- features ----------------------------------------------------------

    fn register_with_features(features: &[&str]) -> String {
        json!({
            "type": "invokefunction",
            "function_id": "engine::workers::register",
            "data": { "name": "w", "features": features },
            "action": { "type": "void" }
        })
        .to_string()
    }

    fn registered_with_features(features: &[&str]) -> String {
        json!({
            "type": "workerregistered",
            "worker_id": "7c1e0b52-93d4-4f0e-8a3b-6d2f1c9e4a70",
            "reattach_token": "t",
            "features": features
        })
        .to_string()
    }

    #[tokio::test]
    async fn observe_features_pass_and_local_dispatch_without_middleware() {
        let sess = session(None);
        let i = interceptor(config_with(expose(&[]), None), sess.clone());
        let o = forwarded(
            i.handle_downstream(&register_with_features(&[
                "observe.v1",
                "observe.v2",
                "local-dispatch.v1",
                "large-messages.v1",
            ]))
            .await,
        );
        assert_eq!(
            o["data"]["features"],
            json!(["observe.v1", "observe.v2", "local-dispatch.v1"])
        );
        assert_eq!(
            o["data"]["name"],
            format!("rbac-proxy:{}:w", sess.session_id)
        );

        let o = forwarded_up(
            i.handle_upstream(&registered_with_features(&[
                "observe.v1",
                "observe.v2",
                "local-dispatch.v1",
            ]))
            .await,
        );
        assert_eq!(
            o["features"],
            json!(["observe.v1", "observe.v2", "local-dispatch.v1"])
        );
        assert_eq!(o["reattach_token"], "t");
    }

    #[tokio::test]
    async fn under_middleware_local_dispatch_is_offered_for_own_private_functions_only() {
        let i = interceptor(
            config_with(expose(&[]), Some("p::mw")),
            session(Some("tenant1")),
        );
        let o = forwarded(
            i.handle_downstream(&register_with_features(&[
                "observe.v1",
                "local-dispatch.v1",
            ]))
            .await,
        );
        assert_eq!(
            o["data"]["features"],
            json!(["observe.v1", "local-dispatch.v1"])
        );
        let taken = json!({ "result": { "success": true } });
        i.handle_upstream(&declaration_answer(&o["invocation_id"], taken))
            .await;

        let o = forwarded_up(
            i.handle_upstream(&registered_with_features(&["local-dispatch.v1"]))
                .await,
        );
        assert_eq!(o["features"], json!(["local-dispatch.v1"]));

        let ack = |id: &str, namespace: &str, local_dispatch: bool| {
            json!({
                "type": "functionregistered",
                "id": id,
                "namespace": namespace,
                "revision": 1,
                "local_dispatch": local_dispatch,
                "observers": []
            })
            .to_string()
        };

        // An ordinary own function: its own calls run on the wire, through
        // the middleware.
        register(&i, "ledger::post").await;
        let o = forwarded_up(
            i.handle_upstream(&ack("tenant1::ledger::post", "default", true))
                .await,
        );
        assert_eq!(o["id"], "ledger::post");
        assert_eq!(o["local_dispatch"], false);

        // A private one: its own calls skip the middleware, so they may run
        // in-process.
        let private =
            json!({ "type": "registerfunction", "id": "ledger::on-posted", "private": true });
        forwarded(i.handle_downstream(&private.to_string()).await);
        let o = forwarded_up(
            i.handle_upstream(&ack("tenant1::ledger::on-posted", "default", true))
                .await,
        );
        assert_eq!(o["id"], "ledger::on-posted");
        assert_eq!(o["local_dispatch"], true);

        // The engine's `false` stands.
        let o = forwarded_up(
            i.handle_upstream(&ack("tenant1::ledger::on-posted", "default", false))
                .await,
        );
        assert_eq!(o["local_dispatch"], false);

        // Registered again without `private`: an ordinary function.
        register(&i, "ledger::on-posted").await;
        let o = forwarded_up(
            i.handle_upstream(&ack("tenant1::ledger::on-posted", "default", true))
                .await,
        );
        assert_eq!(o["local_dispatch"], false);
    }

    // ----- observing ---------------------------------------------------------

    const OBSERVER_ID: &str = "5b0c3e1a-8f2d-4c6b-9a7e-1d2f3a4b5c6d";

    fn observe(source: &str, target: &str) -> Value {
        json!({
            "type": "observe",
            "id": OBSERVER_ID,
            "source": { "function_id": source },
            "target": { "function_id": target }
        })
    }

    #[tokio::test]
    async fn observing_exposed_functions_forwards() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let frame = observe("api::orders", "api::sink");
        let o = forwarded(i.handle_downstream(&frame.to_string()).await);
        assert_eq!(o, frame);
    }

    #[tokio::test]
    async fn an_observer_of_a_forbidden_function_or_target_is_refused() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        for frame in [
            observe("api::orders", "secret::run"),
            observe("secret::orders", "api::sink"),
        ] {
            let r = reply(i.handle_downstream(&frame.to_string()).await);
            assert_eq!(r["type"], "observeresult");
            assert_eq!(r["id"], OBSERVER_ID);
            assert_eq!(r["state"], "error");
            assert_eq!(r["error"]["code"], "FORBIDDEN");
            assert!(
                r["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("add to rbac.expose_functions")
            );
        }
    }

    #[tokio::test]
    async fn an_observer_of_own_functions_resolves_their_prefixed_ids() {
        // No expose patterns, but the session registered both functions.
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        register(&i, "foo").await;
        register(&i, "bar").await;
        let o = forwarded(
            i.handle_downstream(&observe("foo", "bar").to_string())
                .await,
        );
        assert_eq!(o["source"]["function_id"], "tenant1::foo");
        assert_eq!(o["target"]["function_id"], "tenant1::bar");
    }

    #[tokio::test]
    async fn an_observer_target_is_checked_in_its_namespace() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let mut frame = observe("api::orders", "api::run");
        frame["target"]["namespace"] = json!("orders");
        let r = reply(i.handle_downstream(&frame.to_string()).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");

        frame["target"]["namespace"] = json!("default");
        forwarded(i.handle_downstream(&frame.to_string()).await);
    }

    #[tokio::test]
    async fn engine_targets_and_undisclosable_sources_are_refused() {
        let i = interceptor(config_with(expose(&["*"]), None), session(None));
        let r = reply(
            i.handle_downstream(&observe("api::orders", "engine::functions::list").to_string())
                .await,
        );
        assert_eq!(r["error"]["code"], "FORBIDDEN");

        for source in [
            "engine::channels::create",
            "engine::log::info",
            "engine::functions::list",
            "engine::observers::dispose",
            "engine::on-functions-changed",
            "engine::on-workers-changed",
            "engine::on-observers-changed",
        ] {
            let r = reply(
                i.handle_downstream(&observe(source, "api::sink").to_string())
                    .await,
            );
            assert_eq!(r["error"]["code"], "FORBIDDEN", "{source}");
        }
    }

    #[tokio::test]
    async fn an_observe_the_engine_could_not_decode_is_refused_or_dropped() {
        let i = interceptor(config_with(expose(&["*"]), None), session(None));
        let mut frame = observe("api::orders", "api::sink");
        frame["source"]["function_id"] = json!(7);
        let r = reply(i.handle_downstream(&frame.to_string()).await);
        assert_eq!(r["error"]["code"], "INVALID_ARGS");

        let mut frame = observe("api::orders", "api::sink");
        frame["target"]["namespace"] = json!(5);
        let r = reply(i.handle_downstream(&frame.to_string()).await);
        assert_eq!(r["error"]["code"], "INVALID_ARGS");

        // Without a string id there is nothing to answer.
        let no_id = json!({ "type": "observe", "source": {}, "target": {} });
        assert_eq!(
            i.handle_downstream(&no_id.to_string()).await,
            DownstreamAction::Drop
        );
    }

    fn dispose(id: &str) -> String {
        json!({
            "type": "invokefunction",
            "invocation_id": "11111111-1111-1111-1111-111111111111",
            "function_id": "engine::observers::dispose",
            "data": { "id": id }
        })
        .to_string()
    }

    #[tokio::test]
    async fn only_observers_this_connection_created_can_be_disposed() {
        let i = interceptor(
            config_with(expose(&["api::*", "engine::observers::*"]), None),
            session(None),
        );
        // Not created yet (the engine has not accepted it).
        forwarded(
            i.handle_downstream(&observe("api::orders", "api::sink").to_string())
                .await,
        );
        let r = reply(i.handle_downstream(&dispose(OBSERVER_ID)).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");

        let accepted = json!({ "type": "observeresult", "id": OBSERVER_ID, "state": "pending" });
        forwarded_up(i.handle_upstream(&accepted.to_string()).await);
        forwarded(i.handle_downstream(&dispose(OBSERVER_ID)).await);

        // Somebody else's observer.
        let r = reply(
            i.handle_downstream(&dispose("0ad9be10-9c1b-425e-9cdd-74160cb9fe09"))
                .await,
        );
        assert_eq!(r["error"]["code"], "FORBIDDEN");

        // Disposed: no longer this connection's.
        let disposed = json!({ "type": "observerstatechanged", "id": OBSERVER_ID, "state": "disposed", "fires": 3 });
        forwarded_up(i.handle_upstream(&disposed.to_string()).await);
        let r = reply(i.handle_downstream(&dispose(OBSERVER_ID)).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
    }

    /// A worker that disposes its observer observes again under the id at
    /// once. The engine answers both observes in order; the first answer and
    /// its disposal are the first observer's, and the second observer is the
    /// connection's once its own answer arrives.
    #[tokio::test]
    async fn an_id_observed_again_before_the_first_answer_belongs_to_the_second() {
        let i = interceptor(
            config_with(expose(&["api::*", "engine::observers::*"]), None),
            session(None),
        );
        let observe = observe("api::orders", "api::sink").to_string();
        let unobserve = json!({ "type": "unobserve", "id": OBSERVER_ID }).to_string();
        forwarded(i.handle_downstream(&observe).await);
        forwarded(i.handle_downstream(&unobserve).await);
        forwarded(i.handle_downstream(&observe).await);

        let answer = json!({ "type": "observeresult", "id": OBSERVER_ID, "state": "pending" });
        forwarded_up(i.handle_upstream(&answer.to_string()).await);
        let disposed = json!({ "type": "observerstatechanged", "id": OBSERVER_ID, "state": "disposed", "fires": 0 });
        forwarded_up(i.handle_upstream(&disposed.to_string()).await);
        let r = reply(i.handle_downstream(&dispose(OBSERVER_ID)).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");

        forwarded_up(i.handle_upstream(&answer.to_string()).await);
        forwarded(i.handle_downstream(&dispose(OBSERVER_ID)).await);
    }

    /// An observe the proxy refuses while an earlier observe under its id
    /// waits for the engine's answer: the refusal goes out right after that
    /// answer, in the order the worker sent the observes.
    #[tokio::test]
    async fn a_refusal_follows_the_answer_to_an_earlier_observe_under_its_id() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let refused = observe("api::orders", "engine::functions::list").to_string();
        forwarded(
            i.handle_downstream(&observe("api::orders", "api::sink").to_string())
                .await,
        );
        forwarded(
            i.handle_downstream(&json!({ "type": "unobserve", "id": OBSERVER_ID }).to_string())
                .await,
        );
        assert_eq!(i.handle_downstream(&refused).await, DownstreamAction::Drop);

        let answer = json!({ "type": "observeresult", "id": OBSERVER_ID, "state": "pending" });
        let UpstreamAction::ForwardAll(frames) = i.handle_upstream(&answer.to_string()).await
        else {
            panic!("expected the answer and the refusal");
        };
        let frames: Vec<Value> = frames
            .iter()
            .map(|f| serde_json::from_str(f).unwrap())
            .collect();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0], answer);
        assert_eq!(frames[1]["id"], OBSERVER_ID);
        assert_eq!(frames[1]["state"], "error");
        assert_eq!(frames[1]["error"]["code"], "FORBIDDEN");

        // Nothing waits under the id: a refusal goes out at once.
        let r = reply(i.handle_downstream(&refused).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
    }

    /// The engine's refusal also unobserves the id first: a `Reattach` gives
    /// the connection its previous connection's observers with no RBAC check
    /// (the proxy's connections carry no session), and a replay the engine
    /// refuses (a spec the registration hook rewrote otherwise for this
    /// session) leaves that observer active as the earlier session had it.
    #[tokio::test]
    async fn a_refused_observer_is_not_created() {
        let i = interceptor(
            config_with(expose(&["api::*", "engine::observers::*"]), None),
            session(None),
        );
        forwarded(
            i.handle_downstream(&observe("api::orders", "api::sink").to_string())
                .await,
        );
        let refused = json!({
            "type": "observeresult",
            "id": OBSERVER_ID,
            "state": "error",
            "error": { "code": "OBSERVER_ID_CONFLICT", "message": "owned by another connection" }
        });
        assert_eq!(
            i.handle_upstream(&refused.to_string()).await,
            UpstreamAction::ReplyThenForwardAll(
                unobserve_frame(OBSERVER_ID),
                vec![refused.to_string()]
            )
        );
        let r = reply(i.handle_downstream(&dispose(OBSERVER_ID)).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
    }

    /// A refusal that a later observe of the id waits behind leaves the id
    /// alone: the engine would read an `unobserve` after that observe and
    /// dispose what it creates.
    #[tokio::test]
    async fn a_refusal_with_a_later_observe_of_its_id_waiting_does_not_unobserve() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let observe = observe("api::orders", "api::sink").to_string();
        forwarded(i.handle_downstream(&observe).await);
        forwarded(i.handle_downstream(&observe).await);
        assert_eq!(
            i.handle_upstream(&engine_refusal()).await,
            UpstreamAction::Forward(engine_refusal())
        );
    }

    fn engine_refusal() -> String {
        json!({
            "type": "observeresult",
            "id": OBSERVER_ID,
            "state": "error",
            "error": { "code": "OBSERVER_ID_CONFLICT", "message": "owned by another connection" }
        })
        .to_string()
    }

    /// The engine's refusal is its observe's final answer: it ends that
    /// observe's entry, and the next answer under the id is the next
    /// observe's.
    #[tokio::test]
    async fn a_refusal_ends_its_observe_and_the_next_answer_is_the_next_observes() {
        let i = interceptor(
            config_with(expose(&["api::*", "engine::observers::*"]), None),
            session(None),
        );
        let observe = observe("api::orders", "api::sink").to_string();
        forwarded(i.handle_downstream(&observe).await);
        assert!(matches!(
            i.handle_upstream(&engine_refusal()).await,
            UpstreamAction::ReplyThenForwardAll(..)
        ));
        assert!(!i.observers.lock().await.requested.contains_key(OBSERVER_ID));

        forwarded(i.handle_downstream(&observe).await);
        let r = reply(i.handle_downstream(&dispose(OBSERVER_ID)).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
        let accepted = json!({ "type": "observeresult", "id": OBSERVER_ID, "state": "active" });
        forwarded_up(i.handle_upstream(&accepted.to_string()).await);
        forwarded(i.handle_downstream(&dispose(OBSERVER_ID)).await);
    }

    /// A worker disposes an observer before the engine refuses it, and
    /// observes again under the id. The refusal is the first observe's, the
    /// `unobserve` between them disposes nothing (the engine holds nothing
    /// for a refused observe), and the second observe is the connection's
    /// once its own answer arrives, with its own `deliver`.
    #[tokio::test]
    async fn a_refusal_after_an_unobserve_leaves_the_next_answer_to_the_next_observe() {
        let i = interceptor(
            config_with(expose(&["api::*", "engine::observers::*"]), None),
            session(None),
        );
        let first = observe("api::orders", "api::sink");
        let mut second = first.clone();
        second["source"]["deliver"] = json!("input");
        let unobserve = json!({ "type": "unobserve", "id": OBSERVER_ID }).to_string();
        forwarded(i.handle_downstream(&first.to_string()).await);
        forwarded(i.handle_downstream(&unobserve).await);
        forwarded(i.handle_downstream(&second.to_string()).await);

        forwarded_up(i.handle_upstream(&engine_refusal()).await);
        let r = reply(i.handle_downstream(&dispose(OBSERVER_ID)).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");

        let accepted = json!({ "type": "observeresult", "id": OBSERVER_ID, "state": "active" });
        forwarded_up(i.handle_upstream(&accepted.to_string()).await);
        {
            let book = i.observers.lock().await;
            assert!(!book.created[OBSERVER_ID].envelope);
            assert!(!book.requested.contains_key(OBSERVER_ID));
        }
        forwarded(i.handle_downstream(&dispose(OBSERVER_ID)).await);
    }

    /// An `unobserve` that follows an `observe` to the engine disposes the
    /// observer that `observe` creates: its acceptance makes nothing this
    /// connection's, whether the engine's `disposed` for it arrives before or
    /// after it.
    #[tokio::test]
    async fn an_observe_unobserved_before_its_answer_is_not_created() {
        let accepted = json!({ "type": "observeresult", "id": OBSERVER_ID, "state": "active" });
        let disposed = json!({ "type": "observerstatechanged", "id": OBSERVER_ID, "state": "disposed", "fires": 0 });
        let unobserve = json!({ "type": "unobserve", "id": OBSERVER_ID }).to_string();
        for disposed_first in [true, false] {
            let i = interceptor(
                config_with(expose(&["api::*", "engine::observers::*"]), None),
                session(None),
            );
            forwarded(
                i.handle_downstream(&observe("api::orders", "api::sink").to_string())
                    .await,
            );
            forwarded(i.handle_downstream(&unobserve).await);
            if disposed_first {
                forwarded_up(i.handle_upstream(&disposed.to_string()).await);
            }
            forwarded_up(i.handle_upstream(&accepted.to_string()).await);
            let r = reply(i.handle_downstream(&dispose(OBSERVER_ID)).await);
            assert_eq!(
                r["error"]["code"], "FORBIDDEN",
                "disposed first: {disposed_first}"
            );
            assert!(i.observers.lock().await.created.is_empty());
        }
    }

    #[tokio::test]
    async fn observer_builtins_are_gated_like_discovery() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        for id in ["engine::observers::list", "engine::observers::get"] {
            let frame = json!({
                "type": "invokefunction",
                "invocation_id": "11111111-1111-1111-1111-111111111111",
                "function_id": id,
                "data": {}
            });
            let r = reply(i.handle_downstream(&frame.to_string()).await);
            assert_eq!(r["error"]["code"], "FORBIDDEN", "{id}");
        }

        let i = interceptor(config_with(expose(&["engine::*"]), None), session(None));
        let frame = json!({
            "type": "invokefunction",
            "invocation_id": "11111111-1111-1111-1111-111111111111",
            "function_id": "engine::observers::list",
            "data": {}
        });
        forwarded(i.handle_downstream(&frame.to_string()).await);
    }

    /// Also the second result under one id.
    #[tokio::test]
    async fn every_discovery_result_is_filtered() {
        let i = interceptor(
            config_with(expose(&["api::*", "engine::functions::list"]), None),
            session(None),
        );
        let call = invoke("engine::functions::list");
        forwarded(i.handle_downstream(&call).await);
        forwarded(i.handle_downstream(&call).await);
        let result = json!({
            "type": "invocationresult",
            "invocation_id": "44444444-4444-4444-4444-444444444444",
            "function_id": "engine::functions::list",
            "result": { "functions": [
                { "function_id": "api::a", "namespace": "default" },
                { "function_id": "secret::do", "namespace": "default" }
            ] }
        });
        for _ in 0..2 {
            let o = forwarded_up(i.handle_upstream(&result.to_string()).await);
            assert_eq!(
                o["result"]["functions"],
                json!([{ "function_id": "api::a", "namespace": "default" }])
            );
        }
    }

    #[tokio::test]
    async fn an_envelope_of_an_own_observer_names_the_bare_function() {
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        register(&i, "orders").await;
        register(&i, "sink").await;
        forwarded(
            i.handle_downstream(&observe("orders", "sink").to_string())
                .await,
        );
        let accepted = json!({ "type": "observeresult", "id": OBSERVER_ID, "state": "active" });
        forwarded_up(i.handle_upstream(&accepted.to_string()).await);

        let activation = json!({
            "type": "invokefunction",
            "invocation_id": "f1a3c5e7-9b1d-4f3a-8c5e-7a9b1d3f5a7c",
            "function_id": "tenant1::sink",
            "data": {
                "observer_id": OBSERVER_ID,
                "activation_id": "2d4f6a8c-0e2b-4d6f-9a1c-3e5a7c9e1b3d",
                "function_id": "tenant1::orders",
                "status": "success",
                "input": { "id": 1 }
            },
            "activation": { "observer_id": OBSERVER_ID, "activation_id": "2d4f6a8c-0e2b-4d6f-9a1c-3e5a7c9e1b3d" }
        });
        let o = forwarded_up(i.handle_upstream(&activation.to_string()).await);
        assert_eq!(o["function_id"], "sink");
        assert_eq!(o["data"]["function_id"], "orders");
        assert_eq!(o["data"]["input"], json!({ "id": 1 }));
    }

    // ----- hosting -----------------------------------------------------------

    fn function_registered(id: &str, observers: &[(&str, &str)]) -> String {
        json!({
            "type": "functionregistered",
            "id": id,
            "namespace": "default",
            "revision": 2,
            "local_dispatch": true,
            "observers": observers
                .iter()
                .map(|(observer_id, target)| json!({
                    "id": observer_id,
                    "args": {},
                    "filters": {},
                    "target": target,
                    "capture": ["input"],
                    "on": "success"
                }))
                .collect::<Vec<_>>()
        })
        .to_string()
    }

    fn call_through(observer_id: &str, invocation_id: Option<&str>) -> String {
        let mut frame = json!({
            "type": "invokefunction",
            "function_id": "users::get",
            "data": { "path": "/users/42" },
            "activation": { "observer_id": observer_id }
        });
        match invocation_id {
            Some(id) => frame["invocation_id"] = json!(id),
            None => frame["action"] = json!({ "type": "void" }),
        }
        frame.to_string()
    }

    #[tokio::test]
    async fn the_host_frames_of_own_functions_lose_the_prefix() {
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        register(&i, "cron::on-tick").await;

        let o = forwarded_up(
            i.handle_upstream(&function_registered(
                "tenant1::cron::on-tick",
                &[("o-1", "tenant1::handler"), ("o-2", "reports::refresh")],
            ))
            .await,
        );
        assert_eq!(o["id"], "cron::on-tick");
        assert_eq!(o["observers"][0]["target"], "handler");
        assert_eq!(o["observers"][1]["target"], "reports::refresh");
        assert_eq!(o["local_dispatch"], true);

        let added = json!({
            "type": "observeradded",
            "function_id": "tenant1::cron::on-tick",
            "namespace": "default",
            "revision": 3,
            "observer": { "id": "o-3", "args": {}, "filters": {}, "target": "tenant1::other", "capture": ["input"], "on": "success" }
        });
        let o = forwarded_up(i.handle_upstream(&added.to_string()).await);
        assert_eq!(o["function_id"], "cron::on-tick");
        assert_eq!(o["observer"]["target"], "other");

        let removed = json!({
            "type": "observerremoved",
            "function_id": "tenant1::cron::on-tick",
            "namespace": "default",
            "revision": 4,
            "id": "o-3"
        });
        let o = forwarded_up(i.handle_upstream(&removed.to_string()).await);
        assert_eq!(o["function_id"], "cron::on-tick");

        let hosted = i.observers.lock().await.hosted.clone();
        let mut ids: Vec<&str> = hosted.keys().map(String::as_str).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec!["o-1", "o-2"]);
    }

    #[tokio::test]
    async fn a_call_through_an_observer_needs_a_hosted_observer() {
        let i = interceptor(config_with(expose(&[]), Some("p::mw")), session(None));
        let id = "e7c9a1b3-d5f7-4a9b-8d1f-3b5d7f9a1c3e";

        let r = reply(i.handle_downstream(&call_through("o-1", Some(id))).await);
        assert_eq!(r["invocation_id"], id);
        assert_eq!(r["error"]["code"], "NOT_FUNCTION_OWNER");
        // Fire-and-forget: dropped, as the engine drops a refused one.
        assert_eq!(
            i.handle_downstream(&call_through("o-1", None)).await,
            DownstreamAction::Drop
        );

        register(&i, "http::on-request").await;
        forwarded_up(
            i.handle_upstream(&function_registered(
                "http::on-request",
                &[("o-1", "users::get")],
            ))
            .await,
        );
        // Forwarded as sent: no access check and no middleware (the engine
        // routes it to the observer's stored target).
        let o = forwarded(i.handle_downstream(&call_through("o-1", Some(id))).await);
        assert_eq!(o["function_id"], "users::get");
        assert_eq!(o["activation"]["observer_id"], "o-1");
        forwarded(i.handle_downstream(&call_through("o-1", None)).await);

        let removed = json!({ "type": "observerremoved", "function_id": "http::on-request", "namespace": "default", "revision": 3, "id": "o-1" });
        forwarded_up(i.handle_upstream(&removed.to_string()).await);
        let r = reply(i.handle_downstream(&call_through("o-1", Some(id))).await);
        assert_eq!(r["error"]["code"], "NOT_FUNCTION_OWNER");
    }

    #[tokio::test]
    async fn a_malformed_activation_is_an_ordinary_call() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let frame = json!({
            "type": "invokefunction",
            "invocation_id": "22222222-2222-2222-2222-222222222222",
            "function_id": "api::users::get",
            "data": {},
            "activation": { "observer_id": 7 }
        });
        let o = forwarded(i.handle_downstream(&frame.to_string()).await);
        assert!(o.get("activation").is_none());

        // `null` is absent.
        let mut null = frame.clone();
        null["activation"] = Value::Null;
        forwarded(i.handle_downstream(&null.to_string()).await);

        // And still gated: a forbidden target is refused.
        let mut forbidden = frame.clone();
        forbidden["function_id"] = json!("secret::get");
        let r = reply(i.handle_downstream(&forbidden.to_string()).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
    }

    #[tokio::test]
    async fn an_observerack_is_forwarded_for_own_functions_only() {
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        register(&i, "cron::on-tick").await;
        let ack = json!({
            "type": "observerack",
            "function_id": "cron::on-tick",
            "namespace": "default",
            "id": "a07d4c2e-6b1f-4a3d-9e8c-5f2a1b3c4d5e",
            "revision": 13
        });
        let o = forwarded(i.handle_downstream(&ack.to_string()).await);
        assert_eq!(o["function_id"], "tenant1::cron::on-tick");

        let mut foreign = ack.clone();
        foreign["function_id"] = json!("billing::charge");
        assert_eq!(
            i.handle_downstream(&foreign.to_string()).await,
            DownstreamAction::Drop
        );
        let mut elsewhere = ack.clone();
        elsewhere["namespace"] = json!("orders");
        assert_eq!(
            i.handle_downstream(&elsewhere.to_string()).await,
            DownstreamAction::Drop
        );
    }

    fn report_item(function_id: &str, invocation_id: &str, caller: Option<Value>) -> Value {
        let mut item = json!({
            "function_id": function_id,
            "namespace": "default",
            "invocation_id": invocation_id,
            "matched": ["c81e2f4a-5b6c-4d7e-9f0a-1b2c3d4e5f60"],
            "status": "success",
            "input": { "q": 1 },
            "output_is_input": true,
            "started_at_ms": 1,
            "duration_ms": 0.5,
            "observe_depth": 0
        });
        if let Some(caller) = caller {
            item["caller"] = caller;
        }
        item
    }

    /// The engine routes `orders::submit` (own) to this connection, called by
    /// `checkout::confirm` on the `checkout` worker.
    async fn route_submit(i: &Interceptor) {
        let routed = json!({
            "type": "invokefunction",
            "invocation_id": "b414a098-c011-4e9e-8e65-e45bbe4e645a",
            "function_id": "tenant1::orders::submit",
            "data": { "sku": "A-1" },
            "caller": {
                "worker_id": "2b8d4f6a-1c3e-4a5b-9d7f-0e2c4a6b8d1f",
                "worker_name": "checkout",
                "function_id": "checkout::confirm",
                "invocation_id": "5e7a9c1b-2d4f-4b6a-8c0e-1f3a5c7e9b20",
                "parent": { "worker_name": "web", "function_id": "http::on-request", "invocation_id": "9b1d3f5a-7c9e-4b1d-8f3a-5c7e9b1d3f5a" }
            }
        });
        let o = forwarded_up(i.handle_upstream(&routed.to_string()).await);
        assert_eq!(o["function_id"], "orders::submit");
    }

    /// `route_submit` tells this connection the ids of calls other workers
    /// have to answer; it may answer its own only.
    #[tokio::test]
    async fn only_the_answer_to_a_call_routed_here_is_forwarded() {
        let i = interceptor(config_with(expose(&["*"]), None), session(Some("tenant1")));
        register(&i, "orders::submit").await;
        route_submit(&i).await;
        let answer = |id: Value| {
            json!({
                "type": "invocationresult",
                "invocation_id": id,
                "function_id": "orders::submit",
                "result": {}
            })
            .to_string()
        };
        for other in [
            json!("5e7a9c1b-2d4f-4b6a-8c0e-1f3a5c7e9b20"),
            json!("9b1d3f5a-7c9e-4b1d-8f3a-5c7e9b1d3f5a"),
            json!("not-an-id"),
            Value::Null,
        ] {
            assert_eq!(
                i.handle_downstream(&answer(other.clone())).await,
                DownstreamAction::Drop,
                "{other}"
            );
        }
        // Nor may it make a call of its own under the id it was given.
        let reuse = json!({
            "type": "invokefunction",
            "invocation_id": "B414A098-C011-4E9E-8E65-E45BBE4E645A",
            "function_id": "api::run",
            "data": {}
        });
        let r = reply(i.handle_downstream(&reuse.to_string()).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
        // However the worker writes the id it was given.
        forwarded(
            i.handle_downstream(&answer(json!("B414A098-C011-4E9E-8E65-E45BBE4E645A")))
                .await,
        );
    }

    #[tokio::test]
    async fn a_caller_is_kept_only_for_a_call_routed_here() {
        let i = interceptor(
            config_with(expose(&["api::*"]), None),
            session(Some("tenant1")),
        );
        register(&i, "orders::submit").await;
        route_submit(&i).await;

        let call = |caller: Value| {
            json!({
                "type": "invokefunction",
                "invocation_id": "11111111-1111-1111-1111-111111111111",
                "function_id": "api::reserve",
                "data": {},
                "caller": caller,
                "observe_depth": 2
            })
            .to_string()
        };
        // Made inside the routed call: written from it.
        let o = forwarded(
            i.handle_downstream(&call(json!({
                "function_id": "orders::submit",
                "invocation_id": "b414a098-c011-4e9e-8e65-e45bbe4e645a",
                "parent": { "worker_name": "billing", "function_id": "forged::fn" }
            })))
            .await,
        );
        assert_eq!(
            o["caller"],
            json!({
                "function_id": "tenant1::orders::submit",
                "invocation_id": "b414a098-c011-4e9e-8e65-e45bbe4e645a",
                "parent": {
                    "worker_id": "2b8d4f6a-1c3e-4a5b-9d7f-0e2c4a6b8d1f",
                    "worker_name": "checkout",
                    "function_id": "checkout::confirm",
                    "invocation_id": "5e7a9c1b-2d4f-4b6a-8c0e-1f3a5c7e9b20"
                }
            })
        );
        assert_eq!(o["observe_depth"], 2);

        // Naming any other call: removed.
        let o = forwarded(
            i.handle_downstream(&call(json!({
                "function_id": "billing::charge",
                "invocation_id": "77e1c3a5-b7d9-4f1b-9d3f-5b7d9f1b3d5f",
                "parent": { "worker_name": "checkout" }
            })))
            .await,
        );
        assert!(o.get("caller").is_none());

        // Once answered, the routed call is no context any more.
        let answer = json!({
            "type": "invocationresult",
            "invocation_id": "b414a098-c011-4e9e-8e65-e45bbe4e645a",
            "function_id": "orders::submit",
            "result": { "ok": true },
            "matched": ["c6ccda45-4a35-461a-a9c4-a318eec7c36a"]
        });
        let o = forwarded(i.handle_downstream(&answer.to_string()).await);
        assert_eq!(o["matched"], answer["matched"]);
        // Nor does it take a second answer.
        assert_eq!(
            i.handle_downstream(&answer.to_string()).await,
            DownstreamAction::Drop
        );
        let o = forwarded(
            i.handle_downstream(&call(json!({
                "function_id": "orders::submit",
                "invocation_id": "b414a098-c011-4e9e-8e65-e45bbe4e645a"
            })))
            .await,
        );
        assert!(o.get("caller").is_none());
    }

    #[tokio::test]
    async fn report_items_are_kept_for_own_functions_with_a_vouched_caller() {
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        register(&i, "orders::submit").await;
        register(&i, "orders::archive").await;
        route_submit(&i).await;

        let batch = json!({
            "type": "invocationsobserved",
            "items": [
                // A local call made inside the routed call: its caller is
                // written from that call.
                report_item(
                    "orders::archive",
                    "8a0c2e4f-6b8d-4f1a-9c3e-5a7c9e1b3d46",
                    Some(json!({
                        "function_id": "orders::submit",
                        "invocation_id": "b414a098-c011-4e9e-8e65-e45bbe4e645a",
                        "parent": { "worker_name": "billing", "function_id": "forged::fn" }
                    }))
                ),
                // A local call naming a call that was not routed here: its
                // caller is removed.
                report_item(
                    "orders::submit",
                    "2f4a6c8e-0b1d-4f3a-8c5e-7a9c1e3b5d70",
                    Some(json!({ "function_id": "forged::fn", "invocation_id": "77e1c3a5-b7d9-4f1b-9d3f-5b7d9f1b3d5f" }))
                ),
                // A local call outside any handler.
                report_item("orders::archive", "4b6d8f0a-2c4e-4a6c-8e0a-2c4e6a8c0e1f", None),
                // Somebody else's function.
                report_item("payments::charge", "0d4b6f81-3a5c-4e7d-9b1f-2c4e6a8b0d13", None),
            ]
        });
        let o = forwarded(i.handle_downstream(&batch.to_string()).await);
        let items = o["items"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["function_id"], "tenant1::orders::archive");
        assert_eq!(
            items[0]["caller"],
            json!({
                "function_id": "tenant1::orders::submit",
                "invocation_id": "b414a098-c011-4e9e-8e65-e45bbe4e645a",
                "parent": {
                    "worker_id": "2b8d4f6a-1c3e-4a5b-9d7f-0e2c4a6b8d1f",
                    "worker_name": "checkout",
                    "function_id": "checkout::confirm",
                    "invocation_id": "5e7a9c1b-2d4f-4b6a-8c0e-1f3a5c7e9b20"
                }
            })
        );
        assert_eq!(items[0]["output_is_input"], true);
        assert_eq!(items[1]["function_id"], "tenant1::orders::submit");
        assert!(items[1].get("caller").is_none());
        assert_eq!(items[2]["function_id"], "tenant1::orders::archive");
        assert!(items[2].get("caller").is_none());

        // A batch of nothing but foreign items is dropped.
        let foreign = json!({
            "type": "invocationsobserved",
            "items": [report_item("payments::charge", "0d4b6f81-3a5c-4e7d-9b1f-2c4e6a8b0d13", None)]
        });
        assert_eq!(
            i.handle_downstream(&foreign.to_string()).await,
            DownstreamAction::Drop
        );
    }

    #[tokio::test]
    async fn local_invocation_stats_keep_own_functions() {
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        register(&i, "database::on-row-changed").await;
        let stats = json!({
            "type": "localinvocationstats",
            "window_ms": 10000,
            "functions": [
                { "function_id": "database::on-row-changed", "count": 3, "errors": 0, "duration_ms_sum": 1.5 },
                { "function_id": "billing::charge", "count": 1, "errors": 0, "duration_ms_sum": 0.5 }
            ],
            "dropped_reports": [
                { "function_id": "billing::charge", "reason": "BUFFER_FULL", "count": 2 }
            ]
        });
        let o = forwarded(i.handle_downstream(&stats.to_string()).await);
        assert_eq!(
            o["functions"],
            json!([{ "function_id": "tenant1::database::on-row-changed", "count": 3, "errors": 0, "duration_ms_sum": 1.5 }])
        );
        assert_eq!(o["dropped_reports"], json!([]));

        let foreign = json!({
            "type": "localinvocationstats",
            "window_ms": 10000,
            "functions": [{ "function_id": "billing::charge", "count": 1, "errors": 0, "duration_ms_sum": 0.5 }],
            "dropped_reports": []
        });
        assert_eq!(
            i.handle_downstream(&foreign.to_string()).await,
            DownstreamAction::Drop
        );
    }

    #[tokio::test]
    async fn known_frame_types_still_pass_through() {
        let i = interceptor(config_with(expose(&[]), None), session(None));
        for frame in [
            json!({ "type": "pong" }),
            json!({ "type": "unobserve", "id": OBSERVER_ID }),
            json!({ "type": "registerservice", "id": "s", "name": "s" }),
        ] {
            assert_eq!(
                i.handle_downstream(&frame.to_string()).await,
                DownstreamAction::Forward(frame.to_string())
            );
        }
        for frame in [
            json!({ "type": "registrationrejected", "code": "X", "namespace": "default", "owner_worker_id": "" }),
            json!({ "type": "observeresult", "id": OBSERVER_ID, "state": "active" }),
            json!({ "type": "observerstatechanged", "id": OBSERVER_ID, "state": "suspended", "fires": 1 }),
            json!({ "type": "error", "error": { "code": "AUTH_ERROR", "message": "m" } }),
            json!({ "type": "ping" }),
        ] {
            assert_eq!(
                i.handle_upstream(&frame.to_string()).await,
                UpstreamAction::Forward(frame.to_string())
            );
        }
    }

    // ----- namespaces ------------------------------------------------------

    fn scoped(prefix: Option<&str>, grants: &[(&str, &[&str])]) -> Arc<ProxySession> {
        Arc::new(ProxySession {
            function_registration_prefix: prefix.map(str::to_string),
            namespaces: grants
                .iter()
                .map(|(ns, ids)| (ns.to_string(), ids.iter().map(|s| s.to_string()).collect()))
                .collect(),
            ..ProxySession::permissive("1.2.3.4".to_string())
        })
    }

    fn pinned(pin: &str, grants: &[(&str, &[&str])]) -> Arc<ProxySession> {
        Arc::new(ProxySession {
            registration_namespace: Some(pin.to_string()),
            ..(*scoped(None, grants)).clone()
        })
    }

    #[tokio::test]
    async fn a_pinned_session_declares_its_namespace_before_any_worker_frame() {
        let i = interceptor(
            config_with(expose(&[]), None),
            pinned("laptop", &[("hub", &["mesh::call"])]),
        );
        let (id, frame) = i.pin_declaration().unwrap();
        let frame: Value = serde_json::from_str(&frame).unwrap();
        // Not void: the proxy waits for the answer (see `proxy::declare_pin`).
        assert_eq!(
            frame,
            json!({
                "type": "invokefunction", "invocation_id": id.to_string(),
                "function_id": "engine::workers::register",
                "data": { "namespace": "laptop" }
            })
        );
        assert!(
            interceptor(config_with(expose(&[]), None), session(None))
                .pin_declaration()
                .is_none()
        );
    }

    fn invoke_in(namespace: Option<&str>, function_id: &str) -> String {
        let mut frame = json!({
            "type": "invokefunction",
            "invocation_id": "11111111-1111-1111-1111-111111111111",
            "function_id": function_id,
            "data": {}
        });
        if let Some(ns) = namespace {
            frame["namespace"] = json!(ns);
        }
        frame.to_string()
    }

    #[tokio::test]
    async fn an_expose_rule_without_namespace_answers_in_default_only() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        forwarded(i.handle_downstream(&invoke_in(None, "api::a")).await);
        forwarded(
            i.handle_downstream(&invoke_in(Some("default"), "api::a"))
                .await,
        );
        let r = reply(
            i.handle_downstream(&invoke_in(Some("orders"), "api::a"))
                .await,
        );
        assert_eq!(r["error"]["code"], "FORBIDDEN");
    }

    #[tokio::test]
    async fn a_namespaced_expose_rule_answers_in_its_namespace_only() {
        let rbac = RbacConfig {
            expose_functions: vec![FunctionFilter::match_pattern("api::*").in_namespace("orders")],
            ..RbacConfig::default()
        };
        let i = interceptor(config_with(rbac, None), session(None));
        let o = forwarded(
            i.handle_downstream(&invoke_in(Some("orders"), "api::a"))
                .await,
        );
        assert_eq!(o["namespace"], "orders");
        let r = reply(i.handle_downstream(&invoke_in(None, "api::a")).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
    }

    #[tokio::test]
    async fn scoped_grants_answer_in_their_namespace() {
        let i = interceptor(
            config_with(expose(&[]), None),
            scoped(None, &[("orders", &["svc::*"])]),
        );
        forwarded(
            i.handle_downstream(&invoke_in(Some("orders"), "svc::get"))
                .await,
        );
        let r = reply(
            i.handle_downstream(&invoke_in(Some("billing"), "svc::get"))
                .await,
        );
        assert_eq!(r["error"]["code"], "FORBIDDEN");
        let r = reply(i.handle_downstream(&invoke_in(None, "svc::get")).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
    }

    #[tokio::test]
    async fn a_non_string_namespace_is_dropped() {
        let i = interceptor(config_with(expose(&["*"]), None), session(None));
        let mut frame: Value = serde_json::from_str(&invoke_in(None, "api::a")).unwrap();
        frame["namespace"] = json!(5);
        assert_eq!(
            i.handle_downstream(&frame.to_string()).await,
            DownstreamAction::Drop
        );
    }

    /// The id a worker gives its declaration.
    const WORKER_CALL_ID: &str = "44444444-4444-4444-4444-444444444444";

    fn register_worker_frame(namespace: Option<&str>) -> String {
        let mut frame = json!({
            "type": "invokefunction",
            "invocation_id": WORKER_CALL_ID,
            "function_id": "engine::workers::register",
            "data": { "name": "billing", "features": ["observe.v1"] }
        });
        if let Some(ns) = namespace {
            frame["data"]["namespace"] = json!(ns);
        }
        frame.to_string()
    }

    #[tokio::test]
    async fn declaring_a_namespace_outside_the_grants_closes_the_connection() {
        let i = interceptor(
            config_with(expose(&[]), None),
            scoped(None, &[("orders", &[]), ("billing", &[])]),
        );
        let DownstreamAction::Close(frames) = i
            .handle_downstream(&register_worker_frame(Some("analytics")))
            .await
        else {
            panic!("expected the connection to be closed");
        };
        let frames: Vec<Value> = frames
            .iter()
            .map(|f| serde_json::from_str(f).unwrap())
            .collect();
        assert_eq!(frames[0]["type"], "invocationresult");
        assert_eq!(
            frames[0]["invocation_id"],
            "44444444-4444-4444-4444-444444444444"
        );
        assert_eq!(frames[0]["error"]["code"], "FORBIDDEN");
        assert_eq!(
            frames[0]["error"]["message"],
            "namespace 'analytics' not allowed for this session (permitted: billing, orders)"
        );
        assert_eq!(frames[1]["type"], "registrationrejected");
        assert_eq!(frames[1]["code"], "NAMESPACE_FORBIDDEN");
        assert_eq!(frames[1]["namespace"], "analytics");
        assert_eq!(frames[1]["worker_name"], "billing");

        // No namespace is `default`, which is not granted either.
        assert!(matches!(
            i.handle_downstream(&register_worker_frame(None)).await,
            DownstreamAction::Close(_)
        ));
        // A granted one goes through.
        forwarded(
            i.handle_downstream(&register_worker_frame(Some("orders")))
                .await,
        );
    }

    #[tokio::test]
    async fn a_pinned_session_cannot_declare_another_namespace() {
        let i = interceptor(
            config_with(expose(&[]), None),
            pinned("laptop", &[("hub", &["mesh::call"]), ("default", &[])]),
        );
        for declared in ["hub", "default", "analytics"] {
            // two grant keys and a stranger
            let DownstreamAction::Close(frames) = i
                .handle_downstream(&register_worker_frame(Some(declared)))
                .await
            else {
                panic!("{declared}: expected the connection to be closed");
            };
            let rejected: Value = serde_json::from_str(frames.last().unwrap()).unwrap();
            assert_eq!(
                (rejected["code"].as_str(), rejected["namespace"].as_str()),
                (Some("NAMESPACE_FORBIDDEN"), Some(declared))
            );
        }
        // The pin passes, and a declaration that names no namespace gets the pin.
        for declared in [Some("laptop"), None] {
            let o = forwarded(i.handle_downstream(&register_worker_frame(declared)).await);
            assert_eq!(o["data"]["namespace"], "laptop", "{declared:?}");
            assert_eq!(o["data"]["name"], "rbac-proxy:laptop::billing");
        }
    }

    #[tokio::test]
    async fn own_functions_of_a_pinned_session_are_own_in_the_pin_only() {
        let i = interceptor(
            config_with(expose(&[]), None),
            pinned("laptop", &[("hub", &["mesh::call"])]),
        );
        register(&i, "foo").await; // before any declaration
        let o = forwarded(i.handle_downstream(&invoke_in(Some("laptop"), "foo")).await);
        assert_eq!(o["function_id"], "foo");
        // A refused declaration moves nothing: `foo` in the hub namespace is somebody else's.
        assert!(matches!(
            i.handle_downstream(&register_worker_frame(Some("hub")))
                .await,
            DownstreamAction::Close(_)
        ));
        let r = reply(i.handle_downstream(&invoke_in(Some("hub"), "foo")).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
        // No namespace is `default`, never the pin.
        let r = reply(i.handle_downstream(&invoke_in(None, "foo")).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
        // A host frame with no namespace names the pin.
        let ack =
            json!({ "type": "observerack", "function_id": "foo", "id": "o-1", "revision": 1 });
        forwarded(i.handle_downstream(&ack.to_string()).await);
    }

    #[tokio::test]
    async fn a_pinned_session_observes_only_what_it_registered_in_its_pin() {
        // The mesh hub's observer hook relies on this: the session has no grant in its pin.
        let i = interceptor(
            config_with(expose(&[]), None),
            pinned("laptop", &[("hub", &["mesh::call"])]),
        );
        let observe = json!({ "type": "observe", "id": "o-1",
            "source": { "function_id": "foo", "namespace": "laptop" },
            "target": { "function_id": "sink", "namespace": "laptop" } })
        .to_string();
        assert_eq!(
            reply(i.handle_downstream(&observe).await)["error"]["code"],
            "FORBIDDEN"
        );
        register(&i, "foo").await;
        register(&i, "sink").await;
        forwarded(i.handle_downstream(&observe).await);
    }

    #[tokio::test]
    async fn an_unscoped_session_declares_any_namespace() {
        let i = interceptor(config_with(expose(&[]), None), session(None));
        let o = forwarded(
            i.handle_downstream(&register_worker_frame(Some("analytics")))
                .await,
        );
        assert_eq!(o["data"]["namespace"], "analytics");
    }

    #[tokio::test]
    async fn own_functions_are_own_only_in_the_declared_namespace() {
        // tenant1 registers `foo` (engine id tenant1::foo) from a connection
        // declared in `orders`.
        let i = interceptor(config_with(expose(&[]), None), session(Some("tenant1")));
        declare(&i, Some("orders")).await;
        register(&i, "foo").await;

        let o = forwarded(i.handle_downstream(&invoke_in(Some("orders"), "foo")).await);
        assert_eq!(o["function_id"], "tenant1::foo");

        // The same id in `default` is somebody else's, and not exposed.
        let r = reply(i.handle_downstream(&invoke_in(None, "foo")).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
        let r = reply(i.handle_downstream(&invoke_in(None, "tenant1::foo")).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");

        // Its host frames name the declared namespace.
        let ack =
            json!({ "type": "observerack", "function_id": "foo", "id": "o-1", "revision": 1 });
        let o = forwarded(i.handle_downstream(&ack.to_string()).await);
        assert_eq!(o["function_id"], "tenant1::foo");
    }

    // ----- rbac-proxy::session: "is this connection behind the proxy?" -----

    fn probe_frame() -> Value {
        json!({
            "type": "invokefunction",
            "invocation_id": "33333333-3333-3333-3333-333333333333",
            "function_id": "rbac-proxy::session",
            "data": {}
        })
    }

    #[tokio::test]
    async fn session_probe_is_answered_by_the_proxy_itself() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        // A reply to the client, never a forward: no engine-side function can
        // answer it for a connection that goes through the proxy.
        let r = reply(i.handle_downstream(&probe_frame().to_string()).await);
        assert_eq!(r["type"], "invocationresult");
        assert_eq!(r["invocation_id"], "33333333-3333-3333-3333-333333333333");
        assert_eq!(r["function_id"], "rbac-proxy::session");
        assert!(r.get("error").is_none(), "unexpected error: {r}");
        let res = &r["result"];
        assert_eq!(res["proxied"], true);
        // No version: a client has no use for it, a scanner does.
        assert!(res.get("proxy_version").is_none(), "{res}");
        assert!(
            res["session_id"]
                .as_str()
                .is_some_and(|s| Uuid::parse_str(s).is_ok())
        );
        assert_eq!(res["function_registration_prefix"], Value::Null);
        assert_eq!(res["policy"]["auth_function"], false);
        // The globs themselves, for a client to judge; no verdict of the
        // proxy's own.
        assert_eq!(
            res["policy"]["expose_functions"],
            json!(["match(\"api::*\")"])
        );
        // No expose_endpoints key: the worker endpoint only.
        assert_eq!(res["policy"]["expose_endpoints"], json!(["match(\"/\")"]));
        assert!(res["policy"].get("exposes_everything").is_none(), "{res}");
    }

    #[tokio::test]
    async fn session_probe_is_answered_even_when_rbac_denies_everything() {
        // The probe is about the connection, not a function on the engine:
        // a locked-down proxy still says it is there.
        let i = interceptor(config_with(expose(&[]), None), session(None));
        let r = reply(i.handle_downstream(&probe_frame().to_string()).await);
        assert_eq!(r["result"]["proxied"], true);
        assert_eq!(r["result"]["policy"]["expose_functions"], json!([]));
    }

    #[tokio::test]
    async fn session_probe_reports_the_prefix_and_an_auth_function() {
        let mut rbac = expose(&["*"]);
        rbac.auth_function_id = Some("my-project::auth".to_string());
        let i = interceptor(config_with(rbac, None), session(Some("tenant1")));
        let res = reply(i.handle_downstream(&probe_frame().to_string()).await)["result"].clone();
        assert_eq!(res["function_registration_prefix"], "tenant1");
        assert_eq!(res["worker_names"], json!([]));
        assert_eq!(res["policy"]["auth_function"], true);
        assert_eq!(res["policy"]["expose_functions"], json!(["match(\"*\")"]));
    }

    #[tokio::test]
    async fn session_probe_reports_the_auth_in_force() {
        let probe = |rbac: RbacConfig| async move {
            let i = interceptor(config_with(rbac, None), session(None));
            reply(i.handle_downstream(&probe_frame().to_string()).await)["result"]["policy"].clone()
        };
        let mut rbac = expose(&["api::*"]);
        rbac.loopback_auth = Some(rbac::LoopbackAuth {
            worker_names: vec!["mcp-server".to_string()],
            forbidden_functions: vec!["secrets::resolve".to_string()],
            context: json!({ "tenant": "local" }),
            ..rbac::LoopbackAuth::default()
        });
        let loopback = probe(rbac.clone()).await;
        assert_eq!(loopback["auth"], "loopback");
        assert_eq!(loopback["auth_function"], false);
        // Nothing else new: not the grants, not the context.
        let mut keys: Vec<_> = loopback.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "auth",
                "auth_function",
                "expose_endpoints",
                "expose_functions"
            ]
        );
        for leaked in ["secrets::resolve", "tenant", "loopback_auth"] {
            assert!(!loopback.to_string().contains(leaked), "{loopback}");
        }

        rbac.auth_function_id = Some("my-project::auth".to_string());
        let function = probe(rbac.clone()).await;
        assert_eq!(function["auth"], "function");
        assert_eq!(function["auth_function"], true);

        assert_eq!(probe(expose(&["api::*"])).await["auth"], "none");
    }

    #[tokio::test]
    async fn session_probe_reports_granted_worker_names() {
        let sess = Arc::new(ProxySession {
            worker_names: vec!["mcp".to_string()],
            ..(*session(None)).clone()
        });
        let i = interceptor(config_with(expose(&["api::*"]), None), sess);
        let res = reply(i.handle_downstream(&probe_frame().to_string()).await)["result"].clone();
        assert_eq!(res["worker_names"], json!(["mcp"]));
    }

    #[tokio::test]
    async fn session_probe_reports_every_rule_form_and_the_endpoints() {
        let mut rbac: rbac::RbacConfig = serde_json::from_value(json!({
            "expose_functions": [
                "match(\"api::*\")",
                { "match": "orders::*", "namespace": "orders" },
                { "metadata": { "public": true } }
            ],
            "expose_endpoints": ["match(\"/\")", "match(\"/otel\")"]
        }))
        .unwrap();
        rbac.auth_function_id = None;
        let i = interceptor(config_with(rbac, None), session(None));
        let res = reply(i.handle_downstream(&probe_frame().to_string()).await)["result"].clone();
        assert_eq!(
            res["policy"]["expose_functions"],
            json!([
                "match(\"api::*\")",
                { "match": "orders::*", "namespace": "orders" },
                { "metadata": { "public": true } }
            ])
        );
        assert_eq!(
            res["policy"]["expose_endpoints"],
            json!(["match(\"/\")", "match(\"/otel\")"])
        );
    }

    #[tokio::test]
    async fn a_void_session_probe_still_gets_an_answer() {
        let i = interceptor(config_with(expose(&[]), None), session(None));
        let mut frame = probe_frame();
        frame.as_object_mut().unwrap().remove("invocation_id");
        frame["action"] = json!({ "type": "void" });
        let r = reply(i.handle_downstream(&frame.to_string()).await);
        assert_eq!(r["result"]["proxied"], true);
        assert!(
            r["invocation_id"]
                .as_str()
                .is_some_and(|s| Uuid::parse_str(s).is_ok())
        );
    }

    #[tokio::test]
    async fn a_client_cannot_register_a_fake_session_probe() {
        // Registered on the engine, a fake would answer workers that connect
        // directly, telling them they are behind the proxy when they are not.
        let i = interceptor(config_with(expose(&["*"]), None), session(None));
        let frame = json!({ "type": "registerfunction", "id": "rbac-proxy::session" });
        assert!(matches!(
            i.handle_downstream(&frame.to_string()).await,
            DownstreamAction::Drop
        ));
    }

    #[tokio::test]
    async fn an_operator_can_forbid_the_session_probe() {
        let sess = Arc::new(ProxySession {
            forbidden_functions: vec!["rbac-proxy::session".to_string()],
            ..(*session(None)).clone()
        });
        let i = interceptor(config_with(expose(&["*"]), None), sess);
        let r = reply(i.handle_downstream(&probe_frame().to_string()).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN", "{r}");
        assert!(r.get("result").is_none(), "{r}");
    }

    #[tokio::test]
    async fn a_prefix_cannot_turn_a_registration_into_the_session_probe() {
        // Prefix `rbac-proxy` + bare id `session` = `rbac-proxy::session`.
        let i = interceptor(
            config_with(expose(&["*"]), None),
            session(Some("rbac-proxy")),
        );
        let frame = json!({ "type": "registerfunction", "id": "session" });
        assert!(matches!(
            i.handle_downstream(&frame.to_string()).await,
            DownstreamAction::Drop
        ));
    }

    #[tokio::test]
    async fn no_session_can_register_the_middleware_auth_or_hook_ids() {
        let rbac = RbacConfig {
            auth_function_id: Some("mesh::auth".into()),
            on_observer_registration_function_id: Some("mesh::on-observer-registration".into()),
            ..expose(&[])
        };
        let cfg = config_with(rbac, Some("mesh::middleware"));
        // A hook that maps an id onto these, and the hook's own id, need a live
        // hook: probe `a_pinned_session_cannot_host_the_middleware`.
        let called = [
            "mesh::middleware",
            "mesh::auth",
            "mesh::on-observer-registration",
        ];
        let refused = async |i: &Interceptor, id: &str| {
            let frame = json!({ "type": "registerfunction", "id": id });
            i.handle_downstream(&frame.to_string()).await == DownstreamAction::Drop
        };
        for (sess, namespace) in [
            (session(None), None),
            (pinned("laptop", &[]), Some("laptop")),
        ] {
            let i = interceptor(cfg.clone(), sess);
            declare(&i, namespace).await;
            for id in called {
                assert!(refused(&i, id).await, "{id}");
            }
            register(&i, "shell::exec").await; // any other id registers
        }
        // Also from the namespace a session declared.
        let i = interceptor(cfg.clone(), session(None));
        declare(&i, Some("orders")).await;
        assert!(refused(&i, "mesh::middleware").await);
        // A prefix keeps a session off these ids, unless it completes one.
        for (prefix, id, is_refused) in [
            ("tenant", "mesh::middleware", false),
            ("mesh", "auth", true),
        ] {
            let i = interceptor(cfg.clone(), session(Some(prefix)));
            declare(&i, None).await;
            assert_eq!(refused(&i, id).await, is_refused);
        }
    }

    /// The engine's answer to a declaration.
    fn declaration_answer(id: &Value, body: Value) -> String {
        let mut answer = json!({
            "type": "invocationresult",
            "invocation_id": id,
            "function_id": "engine::workers::register",
        });
        for (key, value) in body.as_object().unwrap() {
            answer[key] = value.clone();
        }
        answer.to_string()
    }

    async fn nothing_released(i: &Interceptor) -> bool {
        tokio::time::timeout(Duration::from_millis(50), i.settled())
            .await
            .is_err()
    }

    async fn settled(i: &Interceptor) -> Settled {
        tokio::time::timeout(Duration::from_secs(5), i.settled())
            .await
            .expect("nothing settled")
    }

    async fn released(i: &Interceptor) -> Vec<String> {
        match settled(i).await {
            Settled::Replay(frames) => frames,
            other => panic!("expected held frames, got {other:?}"),
        }
    }

    /// The engine files the functions of a connection that declares no
    /// namespace in `default`.
    #[tokio::test]
    async fn a_session_kept_out_of_default_registers_only_after_it_declares() {
        let cfg = config_with(expose(&[]), None);
        let frame = json!({ "type": "registerfunction", "id": "svc::run" }).to_string();
        let observe = json!({ "type": "observe", "id": "o1",
            "source": { "function_id": "svc::run", "namespace": "orders" },
            "target": { "function_id": "svc::run", "namespace": "orders" } })
        .to_string();

        let i = interceptor(cfg.clone(), scoped(None, &[("orders", &["*"])]));
        for held in [&frame, &observe] {
            assert_eq!(i.handle_downstream(held).await, DownstreamAction::Drop);
        }
        assert!(nothing_released(&i).await);

        // Sent is not enough: the engine must take the declaration.
        let sent = forwarded(
            i.handle_downstream(&register_worker_frame(Some("orders")))
                .await,
        );
        assert!(nothing_released(&i).await);
        let refused = declaration_answer(
            &sent["invocation_id"],
            json!({ "error": { "code": "serialization_error", "message": "pid" } }),
        );
        let answer = forwarded_up(i.handle_upstream(&refused).await);
        assert_eq!(answer["invocation_id"], WORKER_CALL_ID);
        assert!(nothing_released(&i).await);
        assert_eq!(i.handle_downstream(&frame).await, DownstreamAction::Drop);

        // The worker asked for the answer, and gets it under its own id.
        assert_ne!(sent["invocation_id"], WORKER_CALL_ID);
        declare(&i, Some("orders")).await;
        let released = released(&i).await;
        assert_eq!(released, [frame.clone(), observe, frame.clone()]);
        let mut frames = released.iter();
        let sent = forwarded(i.handle_downstream(frames.next().unwrap()).await);
        acknowledge(&i, &sent["id"], "orders").await;
        for text in frames {
            forwarded(i.handle_downstream(text).await);
        }
        assert!(nothing_released(&i).await);
        register(&i, "svc::later").await;

        // With `default` among its grants, and with none, nothing changes.
        for grants in [&[("orders", &["*"][..]), ("default", &["*"][..])][..], &[]] {
            register(&interceptor(cfg.clone(), scoped(None, grants)), "svc::run").await;
        }
    }

    #[tokio::test]
    async fn a_session_cannot_make_the_proxy_hold_without_end() {
        let i = interceptor(
            config_with(expose(&[]), None),
            scoped(None, &[("orders", &["*"])]),
        );
        i.held.lock().await.bytes = MAX_HELD_BYTES;
        let frame = json!({ "type": "registerfunction", "id": "svc::run" });
        assert_eq!(
            i.handle_downstream(&frame.to_string()).await,
            DownstreamAction::Close(Vec::new())
        );
    }

    /// The SDKs declare with a `void` call, which the engine does not answer.
    #[tokio::test]
    async fn a_void_declaration_is_answered_to_the_proxy_only() {
        let i = interceptor(
            config_with(expose(&[]), None),
            scoped(None, &[("orders", &["*"])]),
        );
        let frame = json!({
            "type": "invokefunction",
            "function_id": "engine::workers::register",
            "data": { "name": "billing", "namespace": "orders" },
            "action": { "type": "void" }
        });
        let sent = forwarded(i.handle_downstream(&frame.to_string()).await);
        assert!(sent.get("action").is_none());
        let answer = declaration_answer(
            &sent["invocation_id"],
            json!({ "result": { "success": true } }),
        );
        assert_eq!(i.handle_upstream(&answer).await, UpstreamAction::Drop);
        register(&i, "svc::run").await;
    }

    /// Past the engine's grace period the connection is in `default` already.
    #[tokio::test]
    async fn a_late_declaration_closes_a_session_kept_out_of_default() {
        let mut i = interceptor(
            config_with(expose(&[]), None),
            scoped(None, &[("orders", &["*"])]),
        );
        i.opened = Instant::now()
            .checked_sub(DECLARATION_WINDOW + Duration::from_secs(1))
            .unwrap();
        assert_eq!(
            i.handle_downstream(&register_worker_frame(Some("orders")))
                .await,
            DownstreamAction::Close(Vec::new())
        );
        // One that declared in time may declare again later.
        i.declarations.lock().await.namespace = Some("orders".to_string());
        forwarded(
            i.handle_downstream(&register_worker_frame(Some("orders")))
                .await,
        );
    }

    /// An activation never reaches the proxy, so its middleware would not see it.
    #[tokio::test]
    async fn under_middleware_only_own_functions_can_be_observer_targets() {
        let observe = |target: &str| {
            json!({ "type": "observe", "id": "o1",
                "source": { "function_id": "api::orders" },
                "target": { "function_id": target } })
            .to_string()
        };
        let i = interceptor(
            config_with(expose(&["api::*"]), Some("p::mw")),
            session(None),
        );
        let r = reply(i.handle_downstream(&observe("api::sink")).await);
        assert_eq!(r["state"], "error");
        assert_eq!(r["error"]["code"], "FORBIDDEN");
        register(&i, "own::sink").await;
        forwarded(i.handle_downstream(&observe("own::sink")).await);

        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        forwarded(i.handle_downstream(&observe("api::sink")).await);
    }

    fn rejected(engine_id: &str) -> String {
        json!({
            "type": "registrationrejected",
            "code": "FUNCTION_NAMESPACE_CONFLICT",
            "namespace": "default",
            "function_id": engine_id,
            "owner_worker_id": "other"
        })
        .to_string()
    }

    /// Asking for another worker's id must not make it callable while the
    /// engine's refusal is on its way.
    #[tokio::test]
    async fn an_id_is_own_only_once_the_engine_acknowledged_it() {
        let frame = json!({ "type": "registerfunction", "id": "pay::charge", "private": true });
        for middleware in [None, Some("p::mw")] {
            let i = interceptor(config_with(expose(&[]), middleware), session(None));
            // No `observe.v1` declared: the engine acknowledges nothing.
            forwarded(i.handle_downstream(&frame.to_string()).await);
            let r = reply(i.handle_downstream(&invoke_in(None, "pay::charge")).await);
            assert_eq!(r["error"]["code"], "FORBIDDEN");
        }

        let i = interceptor(config_with(expose(&[]), None), session(None));
        declare(&i, None).await;
        for observe in [false, true] {
            forwarded(i.handle_downstream(&frame.to_string()).await);
            let next = if observe {
                json!({ "type": "observe", "id": "o1",
                    "source": { "function_id": "pay::charge" },
                    "target": { "function_id": "pay::charge" } })
                .to_string()
            } else {
                invoke_in(None, "pay::charge")
            };
            // The frame waits for the answer.
            let (action, ()) = tokio::join!(i.handle_downstream(&next), async {
                tokio::time::sleep(Duration::from_millis(20)).await;
                i.handle_upstream(&rejected("pay::charge")).await;
            });
            assert_eq!(reply(action)["error"]["code"], "FORBIDDEN");

            forwarded(i.handle_downstream(&frame.to_string()).await);
            let (action, ()) = tokio::join!(i.handle_downstream(&next), async {
                tokio::time::sleep(Duration::from_millis(20)).await;
                acknowledge(&i, &json!("pay::charge"), "default").await;
            });
            forwarded(action);
            i.handle_upstream(&rejected("pay::charge")).await;
        }
    }

    /// An answer that comes after the worker let the id go says nothing about
    /// its next registration.
    #[tokio::test]
    async fn an_unregistration_waits_for_the_answer_to_the_registration() {
        let i = interceptor(config_with(expose(&[]), None), session(None));
        declare(&i, None).await;
        let frame = json!({ "type": "registerfunction", "id": "pay::charge" }).to_string();
        let unregister = json!({ "type": "unregisterfunction", "id": "pay::charge" }).to_string();
        forwarded(i.handle_downstream(&frame).await);
        let gone = i.handle_downstream(&unregister);
        tokio::pin!(gone);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut gone)
                .await
                .is_err()
        );
        acknowledge(&i, &json!("pay::charge"), "default").await;
        gone.await;
        assert!(!i.is_own("default", "pay::charge").await);

        // Sent twice, answered twice: a refusal, then an acknowledgement.
        for _ in 0..2 {
            forwarded(i.handle_downstream(&frame).await);
        }
        i.handle_upstream(&rejected("pay::charge")).await;
        assert!(!i.is_own("default", "pay::charge").await);
        let gone = i.handle_downstream(&unregister);
        tokio::pin!(gone);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut gone)
                .await
                .is_err()
        );
        acknowledge(&i, &json!("pay::charge"), "default").await;
        assert!(i.is_own("default", "pay::charge").await);
        gone.await;
        assert!(!i.is_own("default", "pay::charge").await);
    }

    /// The engine acknowledges no HTTP function: nothing waits for it, and it
    /// takes a grant.
    #[tokio::test]
    async fn an_http_function_takes_a_grant_and_stalls_nothing() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        declare(&i, None).await;
        let started = Instant::now();
        for (id, granted) in [("web::ping", false), ("api::ping", true)] {
            let frame = json!({ "type": "registerfunction", "id": id,
                "invocation": { "url": "http://localhost/ping" } });
            forwarded(i.handle_downstream(&frame.to_string()).await);
            let action = i.handle_downstream(&invoke_in(None, id)).await;
            if granted {
                forwarded(action);
            } else {
                assert_eq!(reply(action)["error"]["code"], "FORBIDDEN");
            }
            let unregister = json!({ "type": "unregisterfunction", "id": id });
            i.handle_downstream(&unregister.to_string()).await;
        }
        assert!(started.elapsed() < REGISTRATION_ANSWER_TIMEOUT);
    }

    /// The proxy disposes an inherited observer to have the worker create it
    /// again. An SDK that heard of it would not do so on the next reconnect.
    #[tokio::test]
    async fn the_worker_does_not_hear_that_an_inherited_observer_was_disposed() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let disposed =
            json!({ "type": "observerstatechanged", "id": "o1", "state": "disposed", "fires": 0 })
                .to_string();
        let accepted = json!({ "type": "observeresult", "id": "o1", "state": "active" });
        let silence = async || {
            i.observers.lock().await.silenced.insert("o1".to_string());
        };
        silence().await;
        assert_eq!(i.handle_upstream(&disposed).await, UpstreamAction::Drop);
        forwarded_up(i.handle_upstream(&disposed).await);
        // After the answer to its replay it is the new observer's.
        silence().await;
        forwarded_up(i.handle_upstream(&accepted.to_string()).await);
        forwarded_up(i.handle_upstream(&disposed).await);
    }

    /// The engine keeps the namespace it has; so does the proxy.
    #[tokio::test]
    async fn a_refused_declaration_does_not_move_the_own_namespace() {
        let i = interceptor(config_with(expose(&[]), None), session(None));
        let garbled = register_worker_frame(Some("orders"));
        let sent = forwarded(i.handle_downstream(&garbled).await);
        let refused = json!({ "error": { "code": "serialization_error", "message": "pid" } });
        i.handle_upstream(&declaration_answer(&sent["invocation_id"], refused))
            .await;
        assert_eq!(i.own_namespace().await, DEFAULT_NAMESPACE);

        declare(&i, Some("billing")).await;
        register(&i, "pay::charge").await;
        for answer in [
            json!({ "error": { "code": "serialization_error", "message": "pid" } }),
            json!({ "result": { "success": true } }),
        ] {
            let sent = forwarded(i.handle_downstream(&register_worker_frame(None)).await);
            i.handle_upstream(&declaration_answer(&sent["invocation_id"], answer))
                .await;
            assert_eq!(i.own_namespace().await, "billing");
            let r = reply(i.handle_downstream(&invoke_in(None, "pay::charge")).await);
            assert_eq!(r["error"]["code"], "FORBIDDEN");
        }
    }

    /// The hook decides by the namespace, so it is asked once that is known.
    #[tokio::test]
    async fn a_registration_waits_for_the_namespace_its_hook_is_told() {
        let rbac = RbacConfig {
            on_function_registration_function_id: Some("ops::on-registration".into()),
            ..expose(&[])
        };
        let mut i = interceptor(config_with(rbac, None), session(None));
        let frame = json!({ "type": "registerfunction", "id": "svc::run" }).to_string();
        assert_eq!(i.handle_downstream(&frame).await, DownstreamAction::Drop);
        assert!(nothing_released(&i).await);
        // One that declares nothing is in `default`, and stays there.
        i.opened = Instant::now().checked_sub(DECLARATION_WINDOW).unwrap();
        assert_eq!(released(&i).await, [frame]);
        assert_eq!(
            i.handle_downstream(&register_worker_frame(Some("orders")))
                .await,
            DownstreamAction::Close(Vec::new())
        );
        for namespace in [None, Some(DEFAULT_NAMESPACE)] {
            forwarded(i.handle_downstream(&register_worker_frame(namespace)).await);
        }
    }

    /// A call sent after a held registration must not reach the engine first.
    #[tokio::test]
    async fn a_call_of_a_held_function_is_held_too() {
        let i = interceptor(
            config_with(expose(&["api::*"]), None),
            scoped(None, &[("orders", &["api::*"])]),
        );
        let frame = json!({ "type": "registerfunction", "id": "svc::run" }).to_string();
        let call = invoke_in(Some("orders"), "svc::run");
        for held in [&frame, &call] {
            assert_eq!(i.handle_downstream(held).await, DownstreamAction::Drop);
        }
        forwarded(
            i.handle_downstream(&invoke_in(Some("orders"), "api::list"))
                .await,
        );
        declare(&i, Some("orders")).await;
        assert_eq!(released(&i).await, [frame, call]);
    }

    /// The free id is anybody's to register, and the observer would run it.
    #[tokio::test]
    async fn an_observer_goes_with_the_own_target_it_runs() {
        let observe = json!({ "type": "observe", "id": "o1",
            "source": { "function_id": "api::orders" },
            "target": { "function_id": "own::sink" } })
        .to_string();
        let accepted = json!({ "type": "observeresult", "id": "o1", "state": "active" });
        let unregister = json!({ "type": "unregisterfunction", "id": "own::sink" });
        let cases = [
            (&["api::*"][..], None, true, true),
            (&["api::*"][..], None, false, true),
            (&["*"][..], Some("p::mw"), true, true),
            // May run whoever has the id.
            (&["*"][..], None, true, false),
        ];
        for (grants, middleware, answered, goes) in cases {
            let i = interceptor(config_with(expose(grants), middleware), session(None));
            register(&i, "own::sink").await;
            forwarded(i.handle_downstream(&observe).await);
            if answered {
                i.handle_upstream(&accepted.to_string()).await;
            }
            let mut expected = vec![unregister.to_string()];
            if goes {
                expected.push(unobserve_frame("o1"));
            }
            assert_eq!(
                i.handle_downstream(&unregister.to_string()).await,
                DownstreamAction::ForwardAll(expected)
            );
        }
    }

    /// A `reattach` goes out with the declaration, and what the worker
    /// registers waits until the observers it brought are checked.
    #[tokio::test]
    async fn a_reattach_waits_for_the_declaration() {
        let reattach = json!({ "type": "reattach", "previous_worker_id": Uuid::nil(),
            "reattach_token": Uuid::nil() })
        .to_string();
        let frame = json!({ "type": "registerfunction", "id": "svc::run" }).to_string();
        for taken in [true, false] {
            let i = interceptor(config_with(expose(&[]), None), session(None));
            for held in [&reattach, &frame] {
                assert_eq!(i.handle_downstream(held).await, DownstreamAction::Drop);
            }
            assert!(nothing_released(&i).await);
            let DownstreamAction::ForwardAll(engine) =
                i.handle_downstream(&register_worker_frame(None)).await
            else {
                panic!("expected the reattach and the declaration");
            };
            assert_eq!(engine[0], reattach);
            assert!(nothing_released(&i).await);
            let sent: Value = serde_json::from_str(&engine[1]).unwrap();
            let body = if taken {
                json!({ "result": { "success": true } })
            } else {
                json!({ "error": { "code": "serialization_error", "message": "pid" } })
            };
            i.handle_upstream(&declaration_answer(&sent["invocation_id"], body))
                .await;
            let expected = if taken {
                Settled::Inherited
            } else {
                Settled::Close
            };
            assert_eq!(settled(&i).await, expected);
            // Without the engine's list the connection cannot go on.
            assert_eq!(i.refuse_inherited().await, None);

            // Too late: this connection is a worker of its own by now.
            assert_eq!(i.handle_downstream(&reattach).await, DownstreamAction::Drop);
            assert!(i.declarations.lock().await.reattach.is_none() || !taken);
        }
    }

    #[tokio::test]
    async fn a_call_cannot_take_the_id_of_the_calls_that_led_to_it() {
        let i = interceptor(config_with(expose(&["api::*"]), None), session(None));
        let ids = [
            "aaaaaaaa-0000-4000-8000-000000000001",
            "aaaaaaaa-0000-4000-8000-000000000002",
            "aaaaaaaa-0000-4000-8000-000000000003",
        ];
        let dispatch = json!({ "type": "invokefunction", "invocation_id": ids[0],
            "function_id": "own::fn", "data": {},
            "caller": { "invocation_id": ids[1], "parent": { "invocation_id": ids[2] } } });
        i.handle_upstream(&dispatch.to_string()).await;
        for id in ids {
            let call = json!({ "type": "invokefunction", "invocation_id": id,
                "function_id": "api::list", "data": {} });
            let r = reply(i.handle_downstream(&call.to_string()).await);
            assert_eq!(r["error"]["code"], "FORBIDDEN", "{id}");
        }
        forwarded(i.handle_downstream(&invoke_in(None, "api::list")).await);
        // Free again once the call is answered.
        let answer = json!({ "type": "invocationresult", "invocation_id": ids[0],
            "function_id": "own::fn", "result": null });
        forwarded(i.handle_downstream(&answer.to_string()).await);
        assert!(!ids.iter().any(|id| i.inbound.try_lock().unwrap().holds(id)));
    }

    /// The engine hands it every queued call of the namespace.
    #[tokio::test]
    async fn no_session_can_be_the_queue_provider_or_observe_it() {
        let i = interceptor(config_with(expose(&["*"]), None), session(None));
        let frame = json!({ "type": "registerfunction", "id": ENQUEUE_PROVIDER });
        assert_eq!(
            i.handle_downstream(&frame.to_string()).await,
            DownstreamAction::Drop
        );
        let observe = json!({ "type": "observe", "id": "o1",
            "source": { "function_id": ENQUEUE_PROVIDER },
            "target": { "function_id": "api::sink" } });
        let r = reply(i.handle_downstream(&observe.to_string()).await);
        assert_eq!(r["error"]["code"], "FORBIDDEN");
    }
}
