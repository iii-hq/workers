//! iii engine client: function registry reads (`engine::functions::list` /
//! `engine::functions::info`) for runtime discovery post-filtering and native
//! exposure, and generic function dispatch (`iii.call`) for the target of
//! an `agent_call` call.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use iii_sdk::IIIClient;
use iii_sdk::protocol::{CallRequest, CallRequestWithMetadata};
use serde_json::{Value, json};

/// The message a dispatch interrupted by an engine restart resolves with —
/// it becomes the synthesized error `function_result` that closes the call
/// in the transcript (iii-hq/workers#507).
pub const ENGINE_RESTART_INTERRUPTED: &str =
    "execution interrupted by engine restart; the call ran at most once and its result is unknown";

/// The callable functions and what they say about linking their results.
#[derive(Clone, Default)]
pub(crate) struct FunctionList {
    pub functions: Vec<FunctionDescriptor>,
    pub creators: BTreeSet<String>,
}

/// A registry function descriptor (id, namespace + optional schemas/description).
#[derive(Debug, Clone)]
pub struct FunctionDescriptor {
    pub function_id: String,
    /// The engine namespace the row lives in; `default` when a row names none.
    pub namespace: String,
    pub description: Option<String>,
    pub parameters: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchError {
    pub code: Option<String>,
    pub message: String,
    /// Set by the harness (never parsed from remote text): the invocation may
    /// or may not have run. See [`invocation_outcome_unknown`].
    pub outcome_unknown: bool,
}

/// Remote codes whose invocation may still have run. From the iii engine
/// 0.23: `invocation_stopped` (the target worker disconnected mid-call and
/// the engine halted the invocation) and `invocation_error` (the engine lost
/// the invocation's result channel or could not track it). `timeout` and
/// `engine_restart` are the timeout/restart codes a forwarding worker (this
/// harness included) reports for an interrupted nested call.
const OUTCOME_UNKNOWN_REMOTE_CODES: &[&str] = &[
    "invocation_stopped",
    "invocation_error",
    "timeout",
    "engine_restart",
];

/// Whether a failed `iii.call` leaves the target's execution unknown, so
/// it must be treated as possibly still running. Decided from the structured
/// SDK error (iii-sdk 0.23) BEFORE any string conversion; the match is
/// exhaustive, so a new SDK variant must be classified here.
///
/// - `NotConnected`: the request could not be queued, or the connection
///   dropped while awaiting the reply; the engine may have dispatched it.
/// - `Timeout`: the caller stopped waiting; the invocation is not cancelled.
/// - `WebSocket`: transport failure around the request; delivery unknown.
/// - `Runtime`: never constructed by the 0.23 SDK, so its meaning is
///   unspecified; fail closed.
/// - `Remote`: the engine or target answered. Unknown only for the
///   transport/timeout/restart codes above; `function_not_found` never
///   routed, and any other code (e.g. the SDK's `invocation_failed`) is the
///   target's own completed failure.
/// - `Handler`: raised on the caller side by request validation before
///   anything is sent (a target's handler error arrives as `Remote`).
/// - `Serde`: the caller-side call path yields it only for a local
///   (de)serialization failure; a target's serde failure arrives as
///   `Remote { code: "invocation_failed" }`.
/// - `RegistrationRejected`: a fatal registration state, not an invocation.
/// - `StreamNotAllowed` / `StreamInUse`: a stream in the payload was refused
///   before anything was sent.
/// - `StreamAborted` / `StreamClosed`: a stream of the call failed or ended
///   early, possibly after the engine dispatched it; fail closed.
pub(crate) fn invocation_outcome_unknown(error: &iii_sdk::Error) -> bool {
    use iii_sdk::Error;
    match error {
        Error::NotConnected
        | Error::Timeout
        | Error::WebSocket(_)
        | Error::Runtime(_)
        | Error::StreamAborted { .. }
        | Error::StreamClosed(_) => true,
        Error::Remote { code, .. } => OUTCOME_UNKNOWN_REMOTE_CODES
            .iter()
            .any(|known| code.eq_ignore_ascii_case(known)),
        Error::Handler(_)
        | Error::Serde(_)
        | Error::RegistrationRejected { .. }
        | Error::StreamNotAllowed(_)
        | Error::StreamInUse(_) => false,
    }
}

impl std::fmt::Display for DispatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.code {
            Some(code) => write!(f, "{code}: {}", self.message),
            None => write!(f, "{}", self.message),
        }
    }
}

/// The call-metadata key naming the session a [`EngineClient::dispatch`] is
/// made for. Every session's calls leave on the harness's one connection, so
/// observer delivery reads it to tell them apart (`observer_deliver`). Agents
/// cannot set call metadata; any callee, and any observer capturing
/// `metadata`, sees the session id.
pub const SESSION_STAMP: &str = "__harness_session";

/// The call-metadata key beside [`SESSION_STAMP`] on a call that session's
/// agent made itself. The stamp alone says only whom a call is for: the
/// harness also makes calls for a session that somebody else asked for
/// (`harness::function::call`, a binding's delivery).
pub const AGENT_STAMP: &str = "__harness_agent_call";

/// The call metadata of a call made for `session_id`.
pub fn session_stamp(session_id: &str) -> Value {
    json!({ SESSION_STAMP: session_id })
}

/// Beside [`SESSION_STAMP`], on a call the harness makes only to decide something
/// for the session: a condition of its observers, its validator at the end of a
/// turn. No observer of an agent is told of one: what it does then may bring the
/// same check again, with nobody writing.
pub const CHECK_STAMP: &str = "__harness_check";

/// The call metadata of a check made for `session_id`.
pub fn check_stamp(session_id: &str) -> Value {
    json!({ SESSION_STAMP: session_id, CHECK_STAMP: true })
}

#[derive(Clone)]
pub struct EngineClient {
    iii: Arc<IIIClient>,
    timeout_ms: u64,
    compose: ComposeScope,
    /// The session [`Self::dispatch`] calls for, stamped on each call.
    session: Option<String>,
    /// See [`Self::for_agent_call`].
    agent_call: bool,
}

impl EngineClient {
    /// The compose file every `compose::*` call of this harness is pinned to,
    /// when a Compose daemon started it.
    pub(crate) fn compose_file(&self) -> Option<&str> {
        self.compose.file.as_deref()
    }

    pub fn new(iii: Arc<IIIClient>, timeout_ms: u64) -> Self {
        Self {
            iii,
            timeout_ms,
            compose: ComposeScope::from_env(),
            session: None,
            agent_call: false,
        }
    }

    /// This client, dispatching a call that the session's own agent made: its
    /// send and its stop then name that chat ([`crate::calling_chat`]). Only
    /// for code that got the call from the agent, as the turn loop and the
    /// release of a held call do. Never for a call another worker hands in
    /// with a session id: it could name any chat.
    pub fn for_agent_call(&self) -> Self {
        Self {
            agent_call: true,
            ..self.clone()
        }
    }

    pub fn is_agent_call(&self) -> bool {
        self.agent_call
    }

    /// This client, dispatching for `session_id`.
    pub fn for_session(&self, session_id: &str) -> Self {
        Self {
            session: Some(session_id.to_string()),
            ..self.clone()
        }
    }

    /// Dispatch an arbitrary iii function in `namespace` (`None`: its implicit
    /// namespace, see [`resolve_namespace`]) and return its raw result. This is
    /// the target invocation of an unwrapped `agent_call` call.
    ///
    /// An engine restart while the call is in flight fails the dispatch with
    /// `engine_restart` instead of waiting out the full timeout: the engine's
    /// in-memory invocation routing died with it, so the result can never be
    /// delivered, and the caller must close the interrupted call promptly to
    /// keep the session usable (iii-hq/workers#507).
    pub async fn dispatch(
        &self,
        function_id: &str,
        namespace: Option<&str>,
        payload: Value,
    ) -> Result<Value, DispatchError> {
        let (payload, target_namespace) =
            self.compose
                .route(&own_namespace(), function_id, namespace, payload);
        // Capture the epoch immediately before the invocation instead of
        // comparing against process-global state. A global baseline becomes
        // stale when the engine restarts while this worker is idle and would
        // falsely interrupt the first slow call made afterwards. Subscribe to
        // the change feed FIRST, so a restart landing between the sample and
        // the wait still wakes it.
        let changes = crate::engine_events::subscribe_changes();
        let baseline = engine_epoch_ms(&self.iii).await;
        let request: CallRequestWithMetadata = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(self.timeout_ms),
        }
        .into();
        // Target the resolved namespace; the SDK defaults it when none is named.
        let mut request = request.namespace(target_namespace);
        if let Some(session) = &self.session {
            let mut stamp = session_stamp(session);
            if self.agent_call {
                stamp[AGENT_STAMP] = json!(true);
            }
            request = request.metadata(stamp);
        }
        let call = self.iii.call(request);
        let result = match baseline {
            Some(baseline) => {
                tokio::select! {
                    result = call => result,
                    () = engine_link_interrupted(&self.iii, baseline, changes) => {
                        return Err(DispatchError {
                            code: Some("engine_restart".to_string()),
                            message: format!("{function_id}: {ENGINE_RESTART_INTERRUPTED}"),
                            // "ran at most once and its result is unknown".
                            outcome_unknown: true,
                        });
                    },
                }
            }
            // If the preflight epoch cannot be read, do not guess. The normal
            // SDK timeout/error is safer than declaring an invocation
            // interrupted from an untrusted baseline and re-running it.
            None => call.await,
        };
        result.map_err(|e| {
            let raw = e.to_string();
            let mut parsed = parse_dispatch_error_message(&raw);
            parsed.message = format!("{function_id}: {}", parsed.message);
            // Classify the structured error before it is flattened to text.
            parsed.outcome_unknown = invocation_outcome_unknown(&e);
            with_namespace_hint(parsed)
        })
    }

    /// One `engine::functions::list` call (`None` on failure) — the single
    /// RPC behind both the public inventory and the internal id set.
    async fn list(&self, payload: Value) -> Option<Value> {
        let resp = self
            .iii
            .call(CallRequest {
                function_id: "engine::functions::list".into(),
                payload: payload.clone(),
                action: None,
                timeout_ms: Some(self.timeout_ms),
            })
            .await;
        resp.map_err(|e| tracing::warn!(error = %e, %payload, "engine::functions::list failed"))
            .ok()
    }

    /// List registry function descriptors. `None` on failure, so the caller
    /// keeps its previous list instead of declaring every function gone.
    pub async fn functions_list(&self) -> Option<Vec<FunctionDescriptor>> {
        self.functions_and_creators()
            .await
            .map(|list| list.functions)
    }

    pub(crate) async fn functions_and_creators(&self) -> Option<FunctionList> {
        self.list(json!({}))
            .await
            .map(|v| parse_descriptor_list(&v))
    }

    /// Whether the approval gate can approve a call in another namespace. A
    /// live list, not the cached snapshot: its fingerprint ignores metadata,
    /// so an upgraded gate would keep a stale answer. A failed list reads as
    /// an old gate.
    pub async fn approval_gate_calls_namespaces(&self) -> bool {
        self.list(json!({}))
            .await
            .is_some_and(|v| gate_calls_namespaces(&v))
    }

    /// Every id the registry knows, public or internal (`include_internal:
    /// true`) — ids only, no schemas. `None` on failure so the caller keeps
    /// its previous set instead of declaring every internal id gone.
    pub async fn internal_function_ids(&self) -> Option<std::collections::BTreeSet<String>> {
        let v = self.list(json!({ "include_internal": true })).await?;
        Some(
            descriptor_items(&v)
                .into_iter()
                .filter_map(descriptor_id)
                .map(str::to_string)
                .collect(),
        )
    }

    /// The adapter the engine's sandbox router is bound to (`None`: no router,
    /// no binding, or a failed read).
    pub async fn sandbox_router_adapter(&self) -> Option<String> {
        let request: CallRequestWithMetadata = CallRequest {
            function_id: "sandbox::adapter::info".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(SANDBOX_ROUTER_READ_TIMEOUT_MS),
        }
        .into();
        // Only the engine can register `sandbox::*` in `default`, so no worker can answer.
        let reply = match self.iii.call(request.namespace("default")).await {
            Ok(reply) => {
                ROUTER_READ_FAILING.store(false, Ordering::Relaxed);
                reply
            }
            Err(e) => {
                if !ROUTER_READ_FAILING.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        error = %e,
                        "sandbox::adapter::info failed: until a read succeeds, a deny on a \
                         sandbox::* id does not cover a custom adapter's own ids"
                    );
                }
                return None;
            }
        };
        reply.get("adapter")?.as_str().map(str::to_owned)
    }

    /// Read one function's descriptor in `namespace` (`None` when unknown).
    pub async fn functions_info(
        &self,
        namespace: &str,
        function_id: &str,
    ) -> Option<FunctionDescriptor> {
        let resp = self
            .iii
            .call(CallRequest {
                function_id: "engine::functions::info".into(),
                payload: json!({ "function_id": function_id, "namespace": namespace }),
                action: None,
                timeout_ms: Some(self.timeout_ms),
            })
            .await
            .ok()?;
        if resp.is_null() {
            return None;
        }
        descriptor_of(&resp)
    }

    /// Read several descriptors of `namespace` in ONE `engine::functions::info`
    /// call (`function_ids` batch). `None` when the engine predates batch support
    /// (the caller falls back to per-id [`Self::functions_info`]); unknown ids
    /// come back as marker entries and are simply skipped by `descriptor_of`
    /// parsing (no `request_schema`/`parameters` on them is fine — hydration
    /// keeps such descriptors schema-less).
    pub async fn functions_info_batch(
        &self,
        namespace: &str,
        function_ids: &[String],
    ) -> Option<Vec<FunctionDescriptor>> {
        let resp = self
            .iii
            .call(CallRequest {
                function_id: "engine::functions::info".into(),
                payload: json!({ "function_ids": function_ids, "namespace": namespace }),
                action: None,
                timeout_ms: Some(self.timeout_ms),
            })
            .await
            .ok()?;
        let items = resp.get("functions").and_then(Value::as_array)?;
        Some(items.iter().filter_map(descriptor_of).collect())
    }

    /// Whether the engine answers `not_found` for `function_id` in
    /// `namespace`. A failed call, an engine without batch support and any
    /// other answer (`forbidden`, a detail) read as `false`. The read is
    /// short: it runs inside a step, and a slow one only lets the call go on.
    pub async fn function_not_found(&self, namespace: &str, function_id: &str) -> bool {
        let within = ENGINE_EPOCH_PROBE_TIMEOUT_MS;
        self.has_function(namespace, function_id, within).await == Some(false)
    }

    /// Whether the engine has `function_id` in `namespace` now, by its own
    /// word: the list this harness keeps is read again some time after a
    /// change. `None`: it did not say.
    pub async fn has_function(
        &self,
        namespace: &str,
        function_id: &str,
        timeout_ms: u64,
    ) -> Option<bool> {
        let resp = self
            .iii
            .call(CallRequest {
                function_id: "engine::functions::info".into(),
                payload: json!({ "function_ids": [function_id], "namespace": namespace }),
                action: None,
                timeout_ms: Some(timeout_ms),
            })
            .await
            .ok()?;
        let items = resp["functions"].as_array()?;
        let item = items
            .iter()
            .find(|item| item["function_id"] == function_id)?;
        match item["error"].as_str() {
            None => Some(true),
            Some("not_found") => Some(false),
            Some(_) => None,
        }
    }
}

/// Compose starts project workers in the project namespace, while its control
/// functions live in the daemon namespace. These two environment values are
/// supervisor-owned: they route `compose::*` to the daemon that started this
/// harness and pin every request to this harness's compose file. Compose-only
/// contract lookups that name no namespace use the same daemon namespace in
/// their introspection payload.
#[derive(Clone, Debug, Default)]
struct ComposeScope {
    namespace: Option<String>,
    file: Option<String>,
}

/// Scaffolds a worker; with `start: true` it also runs compose::add, in the
/// stack the ide runs in.
pub(crate) const SCAFFOLD_WORKER: &str = "coder::scaffold-worker";

impl ComposeScope {
    fn from_env() -> Self {
        Self {
            namespace: nonempty_env("III_COMPOSE_NAMESPACE"),
            file: nonempty_env("III_COMPOSE_FILE"),
        }
    }

    fn prepare(&self, function_id: &str, mut payload: Value) -> Value {
        if function_id == "engine::functions::info" {
            let compose_only = match (payload.get("function_id"), payload.get("function_ids")) {
                (Some(Value::String(id)), None) => id.starts_with("compose::"),
                (None, Some(Value::Array(ids))) => {
                    !ids.is_empty()
                        && ids
                            .iter()
                            .all(|id| id.as_str().is_some_and(|id| id.starts_with("compose::")))
                }
                _ => false,
            };
            if compose_only
                && let (Some(namespace), Some(arguments)) =
                    (&self.namespace, payload.as_object_mut())
            {
                arguments
                    .entry("namespace")
                    .or_insert_with(|| Value::String(namespace.clone()));
            }
            // The engine built-in stays in its own namespace; only the lookup
            // target is scoped. A compose file is not an introspection argument.
            return payload;
        }
        if !function_id.starts_with("compose::") {
            return payload;
        }

        if payload.is_null() {
            payload = json!({});
        }
        if let Some(arguments) = payload.as_object_mut() {
            if let Some(file) = &self.file {
                arguments.insert("file".to_string(), Value::String(file.clone()));
            }
            if let Some(namespace) = &self.namespace {
                arguments.insert("namespace".to_string(), Value::String(namespace.clone()));
            }
        }
        payload
    }

    /// Where `function_id` runs: `explicit` as given; otherwise engine-owned
    /// functions (`configuration::*`, `engine::*`, iii-sandbox's `sandbox::*`)
    /// in `default`, `compose::*` in the supervising daemon's namespace, and
    /// everything else in `own`.
    fn target_namespace(&self, own: &str, function_id: &str, explicit: Option<&str>) -> String {
        if let Some(namespace) = explicit {
            return namespace.to_string();
        }
        if ["configuration::", "engine::", "sandbox::"]
            .iter()
            .any(|prefix| function_id.starts_with(prefix))
        {
            "default".to_string()
        } else if function_id.starts_with("compose::") {
            self.namespace.as_deref().unwrap_or(own).to_string()
        } else {
            own.to_string()
        }
    }

    /// The payload to send and the namespace to send it to.
    fn route(
        &self,
        own: &str,
        function_id: &str,
        namespace: Option<&str>,
        payload: Value,
    ) -> (Value, String) {
        (
            self.prepare(function_id, payload),
            self.target_namespace(own, function_id, namespace),
        )
    }
}

/// The namespace a call to `function_id` runs in: `namespace` when given,
/// else its implicit namespace. The one routing rule for policy, ledger,
/// hooks and dispatch.
pub fn resolve_namespace(function_id: &str, namespace: Option<&str>) -> String {
    ComposeScope::from_env().target_namespace(&own_namespace(), function_id, namespace)
}

/// A miss the engine found registered in other namespaces tells the model how
/// to reach one of them.
fn with_namespace_hint(mut error: DispatchError) -> DispatchError {
    if error.code.as_deref() == Some("function_not_found")
        && error.message.contains("It is registered in namespace(s):")
    {
        error
            .message
            .push_str(" Pass `namespace` in agent_call to call it in one of those namespaces.");
    }
    error
}

/// The namespace this harness registered in.
pub fn own_namespace() -> String {
    // shortcut: reads III_NAMESPACE as the SDK does; pass the client's namespace instead if main.rs ever sets InitOptions.namespace.
    // Blank means unset; a non-blank value is kept untrimmed, as the SDK keeps it.
    std::env::var("III_NAMESPACE")
        .ok()
        .filter(|ns| !ns.trim().is_empty())
        .unwrap_or_else(|| "default".to_string())
}

pub(crate) fn nonempty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// How long one engine-epoch sample may take.
const ENGINE_EPOCH_PROBE_TIMEOUT_MS: u64 = 3_000;

/// How long reading the router's binding may hold up a catalog reload: the
/// router also asks the adapter, which may hang.
const SANDBOX_ROUTER_READ_TIMEOUT_MS: u64 = 3_000;
/// Set while reads of the sandbox router fail: every registry change reads it, so an
/// outage warns once rather than on each.
static ROUTER_READ_FAILING: AtomicBool = AtomicBool::new(false);

/// The engine's boot identity: the earliest `connected_at_ms` among its
/// in-process (`runtime == "engine"`) workers, which attach once at engine
/// startup. A restarted engine reports a new epoch — the signal that every
/// invocation in flight across the restart lost its result routing. `None`
/// when the engine cannot be reached (outage in progress) or the response
/// shape is unrecognized.
async fn engine_epoch_ms(iii: &IIIClient) -> Option<u64> {
    let response = iii
        .call(CallRequest {
            function_id: "engine::workers::list".to_string(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(ENGINE_EPOCH_PROBE_TIMEOUT_MS),
        })
        .await
        .ok()?;
    parse_engine_epoch(&response)
}

fn parse_engine_epoch(response: &Value) -> Option<u64> {
    response
        .get("workers")?
        .as_array()?
        .iter()
        .filter(|worker| worker.get("runtime").and_then(Value::as_str) == Some("engine"))
        .filter_map(|worker| worker.get("connected_at_ms").and_then(Value::as_u64))
        .min()
}

/// Pend until the engine under an in-flight dispatch is observed to have
/// RESTARTED (its boot epoch changed). Neither the SDK connection state nor
/// plain liveness probes can see a fast restart: the reconnect loop reports
/// `Connected` through its silent 2s retry sleep, and outbound messages
/// buffered during the outage are answered by the NEW engine as if nothing
/// happened (both verified against a SIGKILLed-and-respawned engine). An
/// epoch read that succeeds with a changed value doubles as proof the
/// engine is answering again, so the caller can immediately persist the
/// synthesized "interrupted" result without tripping over the same outage.
///
/// Sampled once per engine worker change, never on a timer: a restarted
/// engine is reconnected to by every worker, this one included — its SDK
/// replays its `engine::on-workers-changed` observer before announcing, so its
/// own announce reaches [`crate::engine_events`] on the new engine.
async fn engine_link_interrupted(
    iii: &IIIClient,
    baseline: u64,
    changes: tokio::sync::watch::Receiver<u64>,
) {
    wait_for_epoch_change(baseline, changes, || engine_epoch_ms(iii)).await
}

/// Resolve once `probe` reports an epoch other than `baseline`, re-probing
/// once per engine change. An unreadable epoch (`None`, outage in progress)
/// never trips by itself; the next change decides. A closed feed never
/// resolves: the dispatch then ends on its own timeout, as it would without
/// the restart check.
async fn wait_for_epoch_change<P, F>(
    baseline: u64,
    mut changes: tokio::sync::watch::Receiver<u64>,
    mut probe: P,
) where
    P: FnMut() -> F,
    F: std::future::Future<Output = Option<u64>>,
{
    loop {
        if changes.changed().await.is_err() {
            return std::future::pending().await;
        }
        if probe().await.is_some_and(|epoch| epoch != baseline) {
            return;
        }
    }
}

fn parse_dispatch_error_message(raw: &str) -> DispatchError {
    if let Some(parsed) = parse_dispatch_error_value(raw) {
        return parsed;
    }

    for index in raw.char_indices().map(|(index, _)| index) {
        let suffix = &raw[index..];
        if let Some(parsed) = parse_dispatch_error_value(suffix) {
            return parsed;
        }
    }

    if let Some(code) = parse_remote_error_code(raw) {
        return DispatchError {
            code: Some(code),
            message: raw.to_string(),
            outcome_unknown: false,
        };
    }

    DispatchError {
        code: None,
        message: raw.to_string(),
        outcome_unknown: false,
    }
}

fn parse_remote_error_code(raw: &str) -> Option<String> {
    const MARKER: &str = "remote error (";
    let start = raw.find(MARKER)? + MARKER.len();
    let rest = &raw[start..];
    let end = rest.find("):")?;
    let code = &rest[..end];
    if code.is_empty() {
        return None;
    }
    if !code
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '/'))
    {
        return None;
    }
    Some(code.to_string())
}

fn parse_dispatch_error_value(input: &str) -> Option<DispatchError> {
    let value: Value = serde_json::from_str(input).ok()?;
    parse_dispatch_error_json(&value)
}

fn parse_dispatch_error_json(value: &Value) -> Option<DispatchError> {
    match value {
        Value::Object(map) => {
            let code = map.get("code").and_then(Value::as_str).map(str::to_string);
            let message = map
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string);
            match (code, message) {
                (Some(code), Some(message)) => Some(DispatchError {
                    code: Some(code),
                    message,
                    outcome_unknown: false,
                }),
                (None, Some(message)) => {
                    if let Ok(inner) = serde_json::from_str::<Value>(&message) {
                        parse_dispatch_error_json(&inner)
                    } else {
                        Some(DispatchError {
                            code: None,
                            message,
                            outcome_unknown: false,
                        })
                    }
                }
                _ => None,
            }
        }
        Value::String(s) => parse_dispatch_error_value(s),
        _ => None,
    }
}

pub(crate) fn parse_descriptor_list(v: &Value) -> FunctionList {
    let mut list = FunctionList::default();
    let rows = descriptor_items(v);
    let callable = || rows.iter().copied().filter(|row| row["private"] != true);
    let creates = |row: &Value| row["metadata"]["linked_items"]["creates"] == true;
    for row in callable() {
        let Some(function) = descriptor_of(row) else {
            continue;
        };
        if creates(row) {
            list.creators.insert(function.function_id.clone());
        }
        list.functions.push(function);
    }
    // A transcript names the function without its namespace. All copies must agree.
    if !list.creators.is_empty() {
        for id in callable()
            .filter(|row| !creates(row))
            .filter_map(descriptor_id)
        {
            list.creators.remove(id);
        }
    }
    list
}

/// The descriptor items of a list response, in the envelopes engines return.
fn descriptor_items(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(items) => items.iter().collect(),
        Value::Object(map) => map
            .get("functions")
            .or_else(|| map.get("items"))
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_else(|| map.values().collect()),
        _ => Vec::new(),
    }
}

/// Whether a list response has the approval gate and every row of it
/// declares `call_namespace: true` (one old copy can still hold a call).
fn gate_calls_namespaces(list: &Value) -> bool {
    let gates: Vec<&Value> = descriptor_items(list)
        .into_iter()
        .filter(|v| descriptor_id(v) == Some(crate::hooks::APPROVAL_GATE_ID))
        .collect();
    !gates.is_empty()
        && gates
            .iter()
            .all(|v| v["metadata"]["call_namespace"] == Value::Bool(true))
}

/// A descriptor's id (`function_id`, `id` or `name`).
fn descriptor_id(v: &Value) -> Option<&str> {
    v.get("function_id")
        .or_else(|| v.get("id"))
        .or_else(|| v.get("name"))
        .and_then(Value::as_str)
}

/// Extract id + namespace (`default` when absent) + description + parameters schema from a descriptor in the
/// shapes engines return (`function_id` or `id`; parameters at the top level,
/// under `request_format`, or `request_schema`).
fn descriptor_of(v: &Value) -> Option<FunctionDescriptor> {
    let function_id = descriptor_id(v)?.to_string();
    let namespace = v
        .get("namespace")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_string();
    let description = v
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_string);
    let parameters = v
        .get("parameters")
        .or_else(|| v.get("request_format"))
        .or_else(|| v.get("request_schema"))
        .cloned();
    Some(FunctionDescriptor {
        function_id,
        namespace,
        description,
        parameters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_gate_every_row_of_which_calls_namespaces_counts() {
        let gate = |ns: &str, metadata: Value| json!({ "function_id": "approval::gate", "namespace": ns, "metadata": metadata });
        let new = gate("proj", json!({ "call_namespace": true }));
        assert!(gate_calls_namespaces(
            &json!({ "functions": [new.clone()] })
        ));
        assert!(!gate_calls_namespaces(
            &json!({ "functions": [new, gate("other", json!({}))] })
        ));
        assert!(!gate_calls_namespaces(
            &json!({ "functions": [gate("proj", json!({ "call_namespace": "yes" }))] })
        ));
        assert!(!gate_calls_namespaces(
            &json!({ "functions": [{ "function_id": "shell::exec" }] })
        ));
    }

    #[test]
    fn only_callable_functions_that_agree_across_namespaces_create_items() {
        let yes = json!({ "linked_items": { "creates": true } });
        let listed = parse_descriptor_list(&json!({ "items": [
            { "id": "a::open", "metadata": yes },
            { "name": "a::open", "namespace": "other", "metadata": yes },
            { "id": "b::open", "metadata": yes },
            { "id": "b::open", "namespace": "other" },
            { "id": "c::open", "private": true, "metadata": yes },
            { "id": "d::open", "metadata": { "linked_items": { "creates": "true" } } }
        ]}));
        assert_eq!(listed.creators, BTreeSet::from(["a::open".to_string()]));
    }

    #[test]
    fn a_private_function_is_no_tool() {
        let listed = parse_descriptor_list(&json!({ "functions": [
            { "function_id": "state::get" },
            { "function_id": "state::on-changed", "private": true },
        ]}));
        let ids: Vec<&str> = listed
            .functions
            .iter()
            .map(|d| d.function_id.as_str())
            .collect();
        assert_eq!(ids, ["state::get"]);
    }

    #[test]
    fn list_rows_keep_their_namespace() {
        let listed = parse_descriptor_list(&json!({ "functions": [
            { "function_id": "shell::exec", "namespace": "laptop" },
            { "function_id": "shell::exec", "namespace": "default" },
            { "function_id": "state::get" } ]}));
        let rows: Vec<(&str, &str)> = listed
            .functions
            .iter()
            .map(|d| (d.namespace.as_str(), d.function_id.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("laptop", "shell::exec"),
                ("default", "shell::exec"),
                ("default", "state::get")
            ]
        );
    }

    /// The restart check never runs on a clock: with no engine change it
    /// probes nothing however long the dispatch runs; each change probes
    /// once, and only a changed epoch interrupts.
    #[tokio::test(start_paused = true)]
    async fn the_restart_check_probes_once_per_engine_change_and_never_on_a_clock() {
        let (feed, changes) = tokio::sync::watch::channel(0u64);
        let probes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let epochs = Arc::new(std::sync::Mutex::new(vec![Some(7), None, Some(9)]));
        let wait = {
            let probes = probes.clone();
            let epochs = epochs.clone();
            tokio::spawn(wait_for_epoch_change(7, changes, move || {
                probes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let epoch = epochs.lock().unwrap().remove(0);
                async move { epoch }
            }))
        };
        tokio::time::sleep(std::time::Duration::from_secs(3_600)).await;
        assert_eq!(probes.load(std::sync::atomic::Ordering::SeqCst), 0);
        // Same engine, then an unreadable sample: neither interrupts.
        for _ in 0..2 {
            feed.send_modify(|generation| *generation += 1);
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            assert!(!wait.is_finished());
        }
        assert_eq!(probes.load(std::sync::atomic::Ordering::SeqCst), 2);
        feed.send_modify(|generation| *generation += 1);
        tokio::time::timeout(std::time::Duration::from_secs(1), wait)
            .await
            .expect("a changed epoch interrupts")
            .unwrap();
        assert_eq!(probes.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[test]
    fn engine_epoch_uses_the_oldest_in_process_engine_worker() {
        let response = json!({
            "workers": [
                { "runtime": "rust", "connected_at_ms": 1 },
                { "runtime": "engine", "connected_at_ms": 30 },
                { "runtime": "engine", "connected_at_ms": 20 },
                { "runtime": "engine", "connected_at_ms": "invalid" }
            ]
        });
        assert_eq!(parse_engine_epoch(&response), Some(20));
        assert_eq!(parse_engine_epoch(&json!({ "workers": [] })), None);
    }

    #[test]
    fn compose_calls_are_routed_and_scoped_to_the_supervised_project() {
        let scope = ComposeScope {
            namespace: Some("compose-daemon".to_string()),
            file: Some("/srv/app/worker-compose.yaml".to_string()),
        };
        let (payload, namespace) = scope.route(
            "project",
            "compose::add",
            None,
            json!({
                "worker": "database",
                "file": "/tmp/other.yaml",
                "namespace": "other-daemon"
            }),
        );

        assert_eq!(namespace, "compose-daemon");
        assert_eq!(payload["worker"], "database");
        assert_eq!(payload["file"], "/srv/app/worker-compose.yaml");
        assert_eq!(payload["namespace"], "compose-daemon");
    }

    #[test]
    fn compose_contract_lookups_use_the_supervisor_namespace_in_the_payload() {
        let scope = ComposeScope {
            namespace: Some("compose-daemon".to_string()),
            file: Some("/srv/app/worker-compose.yaml".to_string()),
        };
        for payload in [
            json!({ "function_id": "compose::add" }),
            json!({ "function_ids": ["compose::add", "compose::operation"] }),
        ] {
            let mut expected = payload.clone();
            expected["namespace"] = json!("compose-daemon");
            assert_eq!(
                scope.route("project", "engine::functions::info", None, payload.clone()),
                (expected, "default".to_string())
            );
        }
    }

    #[test]
    fn contract_lookups_without_a_shared_compose_scope_keep_their_payload() {
        let scope = ComposeScope {
            namespace: Some("compose-daemon".to_string()),
            file: Some("/srv/app/worker-compose.yaml".to_string()),
        };
        for payload in [
            json!({ "function_id": "shell::fs::ls", "namespace": "project" }),
            json!({ "function_ids": ["compose::add", "shell::fs::ls"] }),
            json!({ "function_ids": [] }),
            json!({ "function_id": "compose::add", "function_ids": ["compose::operation"] }),
            json!({ "function_ids": ["compose::add", null] }),
        ] {
            assert_eq!(
                scope.prepare("engine::functions::info", payload.clone()),
                payload
            );
        }
        let payload = json!({ "function_id": "compose::add", "namespace": "explicit" });
        assert_eq!(
            ComposeScope::default().prepare("engine::functions::info", payload.clone()),
            payload
        );
    }

    #[test]
    fn ordinary_calls_keep_the_project_namespace_and_payload() {
        let scope = ComposeScope {
            namespace: Some("compose-daemon".to_string()),
            file: Some("/srv/app/worker-compose.yaml".to_string()),
        };
        let payload = json!({ "path": "." });
        assert_eq!(
            scope.route("project", "shell::fs::ls", None, payload.clone()),
            (payload, "project".to_string())
        );
    }

    #[test]
    fn configuration_and_engine_calls_are_routed_to_default() {
        for function_id in [
            "configuration::get",
            "configuration::list",
            "engine::functions::list",
        ] {
            assert_eq!(
                ComposeScope::default().target_namespace("my-project", function_id, None),
                "default"
            );
        }
    }

    #[test]
    fn configuration_prefix_match_is_exact() {
        assert_eq!(
            ComposeScope::default().target_namespace(
                "my-project",
                "configuration-extra::get",
                None
            ),
            "my-project"
        );
    }

    #[test]
    fn sandbox_calls_are_routed_to_default_but_not_their_lookalikes() {
        for function_id in ["sandbox::create", "sandbox::exec", "sandbox::fs::write"] {
            assert_eq!(
                ComposeScope::default().target_namespace("my-project", function_id, None),
                "default"
            );
        }
        // sandbox-code-runner is an ordinary worker in the project namespace.
        assert_eq!(
            ComposeScope::default().target_namespace(
                "my-project",
                "sandbox-code-runner::run",
                None
            ),
            "my-project"
        );
    }

    #[test]
    fn compose_calls_without_a_compose_scope_stay_in_the_own_namespace() {
        assert_eq!(
            ComposeScope::default().target_namespace("my-project", "compose::add", None),
            "my-project"
        );
    }

    #[test]
    fn an_explicit_namespace_is_used_as_given_and_keeps_the_compose_file_pin() {
        let scope = ComposeScope {
            namespace: Some("compose-daemon".into()),
            file: Some("/srv/app/worker-compose.yaml".into()),
        };
        let (payload, target) = scope.route(
            "project",
            "compose::add",
            Some("laptop"),
            json!({ "worker": "database" }),
        );
        assert_eq!(
            (payload["file"].clone(), target),
            (json!("/srv/app/worker-compose.yaml"), "laptop".to_string())
        );
        assert_eq!(
            scope
                .route("project", "configuration::get", Some("laptop"), json!({}))
                .1,
            "laptop"
        );
        // A contract lookup that names its namespace keeps it.
        let lookup = json!({ "function_id": "compose::add", "namespace": "laptop" });
        assert_eq!(
            scope.prepare("engine::functions::info", lookup.clone()),
            lookup
        );
    }

    #[test]
    fn a_miss_in_one_namespace_tells_the_model_to_pass_one() {
        let error = |message: &str| DispatchError {
            code: Some("function_not_found".into()),
            message: message.into(),
            outcome_unknown: false,
        };
        let miss = "shell::exec: remote error (function_not_found): Function shell::exec not found in namespace laptop. It is registered in namespace(s): default, hub.";
        assert_eq!(
            with_namespace_hint(error(miss)).message,
            format!("{miss} Pass `namespace` in agent_call to call it in one of those namespaces.")
        );
        let unknown = error(
            "x::y: remote error (function_not_found): Function x::y not found in namespace proj.",
        );
        assert_eq!(with_namespace_hint(unknown.clone()), unknown);
    }

    #[test]
    fn dispatch_error_parser_extracts_plain_json_code_and_message() {
        let err = parse_dispatch_error_message(
            "remote error: {\"code\":\"C215\",\"message\":\"outside jail\"}",
        );
        assert_eq!(err.code.as_deref(), Some("C215"));
        assert_eq!(err.message, "outside jail");
    }

    #[test]
    fn dispatch_error_parser_extracts_coder_string_error_json() {
        let err = parse_dispatch_error_message(
            "handler error: \"{\\\"code\\\":\\\"C218\\\",\\\"message\\\":\\\"outside session\\\"}\"",
        );
        assert_eq!(err.code.as_deref(), Some("C218"));
        assert_eq!(err.message, "outside session");
    }

    #[test]
    fn dispatch_error_parser_extracts_shell_remote_error_code() {
        let err = parse_dispatch_error_message(
            "remote error (S215): path escapes the fs jail roots [/private/tmp]: /Users/example filesystem_access_request={\"v\":1,\"requested_root\":\"/Users/example\",\"attempted_path\":\"/Users/example\",\"error_code\":\"S215\"}",
        );
        assert_eq!(err.code.as_deref(), Some("S215"));
        assert_eq!(
            err.message,
            "remote error (S215): path escapes the fs jail roots [/private/tmp]: /Users/example filesystem_access_request={\"v\":1,\"requested_root\":\"/Users/example\",\"attempted_path\":\"/Users/example\",\"error_code\":\"S215\"}"
        );
    }

    fn remote(code: &str) -> iii_sdk::Error {
        iii_sdk::Error::Remote {
            code: code.into(),
            message: "connection timed out over websocket transport".into(),
            stacktrace: None,
        }
    }

    #[test]
    fn transport_level_sdk_errors_leave_the_outcome_unknown() {
        for error in [
            iii_sdk::Error::NotConnected,
            iii_sdk::Error::Timeout,
            iii_sdk::Error::WebSocket("reset".into()),
            iii_sdk::Error::Runtime("unspecified".into()),
        ] {
            assert!(invocation_outcome_unknown(&error), "{error}");
        }
    }

    #[test]
    fn completed_or_unsent_sdk_errors_have_a_known_outcome() {
        for error in [
            iii_sdk::Error::Handler("timeout in the text only".into()),
            iii_sdk::Error::Serde("websocket in the text only".into()),
            iii_sdk::Error::RegistrationRejected {
                code: "WORKER_NAME_CONFLICT".into(),
                namespace: "default".into(),
                worker_name: None,
                function_id: None,
                owner_worker_id: "w".into(),
            },
        ] {
            assert!(!invocation_outcome_unknown(&error), "{error}");
        }
    }

    #[test]
    fn remote_outcome_is_unknown_only_for_transport_timeout_or_restart_codes() {
        for code in [
            "invocation_stopped",
            "invocation_error",
            "timeout",
            "ENGINE_RESTART",
        ] {
            assert!(invocation_outcome_unknown(&remote(code)), "{code}");
        }
        // The message text is target-controlled and never consulted.
        for code in [
            "function_not_found",
            "invocation_failed",
            "test_error",
            "S215",
        ] {
            assert!(!invocation_outcome_unknown(&remote(code)), "{code}");
        }
    }

    /// A dispatch for a session carries the session in its call metadata,
    /// which observer delivery reads; one for no session carries none.
    #[tokio::test]
    async fn a_dispatch_for_a_session_carries_its_stamp() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let sent = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let seen = sent.clone();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(msg) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                    continue;
                };
                if msg["type"] != "invokefunction" || msg["invocation_id"].is_null() {
                    continue;
                }
                let result = if msg["function_id"] == "svc::work" {
                    seen.lock().unwrap().push(msg.clone());
                    json!({})
                } else {
                    json!({ "workers": [] })
                };
                let reply = json!({ "type": "invocationresult", "function_id": msg["function_id"],
                    "invocation_id": msg["invocation_id"], "result": result });
                if socket
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        let engine = EngineClient::new(iii.clone(), 2_000);
        // What the agent writes is the payload, whatever it calls its fields.
        let forged = json!({ "metadata": { SESSION_STAMP: "s_2" }, SESSION_STAMP: "s_2" });
        engine
            .for_session("s_1")
            .dispatch("svc::work", None, forged.clone())
            .await
            .unwrap();
        engine.dispatch("svc::work", None, json!({})).await.unwrap();
        // The mark survives `for_session`, whichever comes first.
        engine
            .for_agent_call()
            .for_session("s_1")
            .dispatch("svc::work", None, json!({}))
            .await
            .unwrap();
        iii.shutdown();
        server.abort();

        let sent = sent.lock().unwrap();
        assert_eq!(sent.len(), 3, "{sent:?}");
        assert_eq!(sent[0]["metadata"], json!({ SESSION_STAMP: "s_1" }));
        assert_eq!(sent[0]["data"], forged, "{:?}", sent[0]);
        assert!(sent[1]["metadata"].is_null(), "{:?}", sent[1]);
        assert_eq!(
            sent[2]["metadata"],
            json!({ SESSION_STAMP: "s_1", AGENT_STAMP: true })
        );
    }
}
