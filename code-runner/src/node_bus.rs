//! The production [`Engine`] implementation for the node engine: the single
//! seam between this worker and the iii bus.
//!
//! The trait itself, its `Value`-shaped types and the `FakeEngine` test double
//! live in `iii-node-core`, which carries no SDK dependency. This file is the
//! half that owns an `IIIClient`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use iii_sdk::{
    CallAction, CallRequest, Capture, Error, IIIClient, ObserveRejection, Observer, ObserverHandle,
    ObserverOptions, ObserverState, RegisterFunction, Source, Target,
};
use serde_json::{Value, json};

use iii_node_core::engine::{
    CallResult, Engine, GuestCapture, GuestFunctionOptions, GuestObserveInput, GuestObserver,
    HookMethod, ProxyHandler, UnregisterFn, hook_outcome, observer_hook_payload,
    parse_guest_observe,
};

/// Stands in when a caller registers without a description, on this worker's
/// own connection. Shadows the core's constant, which names node-engine —
/// the description a caller reads should name the worker they called.
const DYNAMIC_DESC: &str = "Registered at runtime by code-runner; implemented in JavaScript.";

/// The guest hooks of one function id. Read FRESH on every callback, so a
/// hook set again routes to the newest one without touching the SDK.
#[derive(Default)]
struct GuestHooks {
    added: Option<ProxyHandler>,
    removed: Option<ProxyHandler>,
}

type HookTable = Arc<Mutex<HashMap<String, GuestHooks>>>;
type ObserverTable = Arc<Mutex<HashMap<String, Observer>>>;

pub struct IIIEngine {
    iii: Arc<IIIClient>,
    /// Guest hooks by function id. A function id is in here exactly while
    /// the SDK holds this engine's two adapters for it.
    hooks: HookTable,
    /// Observers of guest functions that have hooks, by observer id: what
    /// `call_observer` calls through, since the SDK builds a call through an
    /// observer from the `Observer` itself and a guest hands back only its
    /// id. Filled by the added adapter, emptied by the removed one.
    observers: ObserverTable,
    /// Observers guests created, by id: what `dispose_observer` disposes.
    handles: Arc<Mutex<HashMap<String, ObserverHandle>>>,
}

impl IIIEngine {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self {
            iii,
            hooks: Arc::default(),
            observers: Arc::default(),
            handles: Arc::default(),
        }
    }

    fn description_or_default<'a>(&self, description: &'a Option<String>) -> &'a str {
        description.as_deref().unwrap_or(DYNAMIC_DESC)
    }

    /// Set or clear one guest hook of `fn_id`. The first hook set for an id
    /// installs BOTH SDK adapters, so this engine sees every observer of the
    /// function arrive and leave whichever hooks the guest wrote; the last
    /// one cleared removes them. A guest hook that is not set answers the
    /// way iii does by default: accept, nothing to tear down.
    fn set_hook(&self, fn_id: String, method: HookMethod, hook: Option<ProxyHandler>) {
        let mut hooks = self.hooks.lock().unwrap();
        let installed = hooks.contains_key(&fn_id);
        let entry = hooks.entry(fn_id.clone()).or_default();
        match method {
            HookMethod::ObserverAdded => entry.added = hook,
            HookMethod::ObserverRemoved => entry.removed = hook,
        }
        let empty = entry.added.is_none() && entry.removed.is_none();
        if empty {
            hooks.remove(&fn_id);
        }
        // The SDK may run a newly set hook at once for observers that are
        // already active, and the adapters lock `hooks`: release it first.
        drop(hooks);

        if empty {
            if installed {
                self.iii.clear_observer_added_for(&fn_id);
                self.iii.clear_observer_removed_for(&fn_id);
                // No removed callback will arrive for these any more.
                self.observers
                    .lock()
                    .unwrap()
                    .retain(|_, obs| obs.function_id() != fn_id);
            }
            return;
        }
        if !installed {
            self.install_adapters(&fn_id);
        }
    }

    fn install_adapters(&self, fn_id: &str) {
        let adapter = Adapter {
            fn_id: fn_id.to_string(),
            hooks: self.hooks.clone(),
            observers: self.observers.clone(),
        };
        let added = adapter.clone();
        self.iii.on_observer_added_for(fn_id, move |obs: Observer| {
            let added = added.clone();
            async move { added.on_added(obs).await }
        });
        let removed = adapter;
        self.iii
            .on_observer_removed_for(fn_id, move |obs: Observer| {
                let removed = removed.clone();
                async move { removed.on_removed(obs).await }
            });
    }

    /// Create the observer now, before the returned future is polled, so a
    /// teardown that disposes it mid-await finds its handle.
    /// A refusal comes with the handle it refused, for `observe` to dispose.
    fn observe_now(&self, input: Value) -> Result<String, (String, Option<ObserverHandle>)> {
        let guest = parse_guest_observe(input).map_err(|e| (e, None))?;
        crate::agent_dispatch::validate_observe(
            &guest.source.function_id,
            &guest.target,
            guest.options.metadata.as_ref(),
        )
        .map_err(|e| (e, None))?;
        let (source, target, options) = sdk_observe(guest).map_err(|e| (e, None))?;
        let handle = self.iii.observe_with(source, target, options);
        // The SDK refuses a malformed observer (an invalid filter), and one
        // under an id another handle of this client holds
        // (`OBSERVER_ID_CONFLICT`), before anything is sent; the holder is
        // untouched. One the engine cannot take (`UNSUPPORTED`) stays held
        // and would be sent with the next connection's replay, so the
        // refused handle is disposed either way: that sends nothing, and
        // frees only what it holds itself.
        if handle.state() == ObserverState::Error {
            let reason = handle
                .reason()
                .map(|r| format!("{}: {}", r.code, r.message))
                .unwrap_or_else(|| "the observer was refused".to_string());
            return Err((reason, Some(handle)));
        }
        let id = handle.id().to_string();
        self.handles.lock().unwrap().insert(id.clone(), handle);
        Ok(id)
    }
}

/// The observer as the guest's hooks see it.
fn guest_observer(obs: &Observer) -> GuestObserver {
    GuestObserver {
        id: obs.id().to_string(),
        function_id: obs.function_id().to_string(),
        args: obs.args_value().clone(),
        filters: obs.filters().clone(),
        target: obs.target().to_string(),
    }
}

/// The SDK hooks of one guest function: what they share with the engine.
#[derive(Clone)]
struct Adapter {
    fn_id: String,
    hooks: HookTable,
    observers: ObserverTable,
}

impl Adapter {
    fn guest_hook(&self, method: HookMethod) -> Option<ProxyHandler> {
        let hooks = self.hooks.lock().unwrap();
        let hooks = hooks.get(&self.fn_id)?;
        match method {
            HookMethod::ObserverAdded => hooks.added.clone(),
            HookMethod::ObserverRemoved => hooks.removed.clone(),
        }
    }

    /// Book the observer, then run the guest's `onObserverAdded`, whose
    /// refusal rejects the observer with the guest's code.
    async fn on_added(&self, obs: Observer) -> Result<(), ObserveRejection> {
        self.observers
            .lock()
            .unwrap()
            .insert(obs.id().to_string(), obs.clone());
        let Some(hook) = self.guest_hook(HookMethod::ObserverAdded) else {
            return Ok(());
        };
        let payload = observer_hook_payload(HookMethod::ObserverAdded, &guest_observer(&obs));
        hook_outcome(hook(payload).await).map_err(|rejection| {
            self.observers.lock().unwrap().remove(obs.id());
            ObserveRejection::new(rejection.code, rejection.message)
        })
    }

    /// Unbook the observer, then run the guest's `onObserverRemoved`. Its
    /// failure is logged; the observer is removed either way.
    async fn on_removed(&self, obs: Observer) {
        self.observers.lock().unwrap().remove(obs.id());
        let Some(hook) = self.guest_hook(HookMethod::ObserverRemoved) else {
            return;
        };
        let payload = observer_hook_payload(HookMethod::ObserverRemoved, &guest_observer(&obs));
        if let Err(error) = hook(payload).await {
            tracing::warn!(
                function_id = %self.fn_id,
                observer_id = %obs.id(),
                %error,
                "guest onObserverRemoved hook failed"
            );
        }
    }
}

/// The 0.26 SDKs' refusal of the removed `source.deliver`. Refused, not
/// dropped: dropped, the default capture would fire the target on other
/// outcomes than the ones asked for, with the envelope instead of the bare
/// input or output it expects.
const REMOVED_DELIVER: &str = "INVALID_ARGS: observe: `source.deliver` was removed: \
     `source.capture` decides which outcomes fire the target and what it receives";

/// Map the guest's observer onto the SDK's builders. Unset fields stay
/// unset, so the engine applies its own defaults. A guest `deliver` is
/// refused, as the 0.26 SDKs refuse `source.deliver`.
fn sdk_observe(guest: GuestObserveInput) -> Result<(Source, Target, ObserverOptions), String> {
    if guest.source.deliver.is_some() {
        return Err(REMOVED_DELIVER.to_string());
    }
    let kept = crate::agent_dispatch::observer_filter(&guest.source.function_id);
    let filters = match (guest.source.filters.map(Value::Object), kept) {
        (Some(own), Some(kept)) => Some(json!({ "$and": [own, kept] })),
        (own, kept) => own.or(kept),
    };
    let mut source = Source::function(guest.source.function_id);
    if let Some(namespace) = guest.source.namespace {
        source = source.namespace(namespace);
    }
    if let Some(args) = guest.source.args {
        source = source.args(Value::Object(args));
    }
    if let Some(filters) = filters {
        source = source.filters(filters);
    }
    if let Some(capture) = guest.source.capture {
        source = source.capture(capture.into_iter().map(|field| match field {
            GuestCapture::Input => Capture::Input,
            GuestCapture::Output => Capture::Output,
            GuestCapture::Error => Capture::Error,
            GuestCapture::Caller => Capture::Caller,
            GuestCapture::Metadata => Capture::Metadata,
        }));
    }
    let mut options = ObserverOptions::default();
    let guest_options = guest.options;
    if let Some(id) = guest_options.id {
        options = options.id(id);
    }
    if let Some(metadata) = guest_options.metadata {
        options = options.metadata(metadata);
    }
    if let Some(max_fires) = guest_options.max_fires {
        options = options.max_fires(max_fires);
    }
    if let Some(expires_in_ms) = guest_options.expires_in_ms {
        options = options.expires_in(Duration::from_millis(expires_in_ms));
    }
    if let Some(max_in_flight) = guest_options.max_in_flight {
        options = options.max_in_flight(max_in_flight);
    }
    Ok((source, Target::function(guest.target), options))
}

/// Decode the guest's action — the JSON text of its action object, such as
/// `{"type":"void"}` or `{"type":"enqueue","queue":"payments"}` — onto the
/// SDK's typed [`CallAction`].
fn parse_call_action(raw: &str) -> Result<CallAction, String> {
    serde_json::from_str(raw).map_err(|e| format!("invalid action {raw:?}: {e}"))
}

impl Engine for IIIEngine {
    fn call(
        &self,
        fn_id: String,
        payload: Value,
        timeout_ms: u64,
        action: Option<String>,
    ) -> BoxFuture<'static, CallResult> {
        let iii = self.iii.clone();
        Box::pin(async move {
            let payload = crate::agent_dispatch::guest_payload(&fn_id, payload);
            crate::agent_dispatch::validate_guest_call(&iii, &fn_id, &payload, timeout_ms).await?;
            let action = action.map(|raw| parse_call_action(&raw)).transpose()?;
            let answer = iii
                .call(CallRequest {
                    function_id: fn_id.clone(),
                    payload,
                    action,
                    timeout_ms: Some(timeout_ms),
                })
                .await
                .map_err(|e| e.to_string())?;
            Ok(crate::agent_dispatch::without_person_only(&fn_id, answer))
        })
    }

    fn call_observer(
        &self,
        observer_id: String,
        payload: Value,
        timeout_ms: u64,
        action: Option<String>,
    ) -> BoxFuture<'static, CallResult> {
        let observer = self.observers.lock().unwrap().get(&observer_id).cloned();
        let iii = self.iii.clone();
        Box::pin(async move {
            let observer = observer.ok_or_else(|| {
                format!("OBSERVER_NOT_FOUND: no observer `{observer_id}` of a code-runner function")
            })?;
            // The observer's creator chose its target; the guest chooses
            // what it receives. An operator-only target stays out of reach
            // here as it does for a direct call, and so does any
            // `harness::send` target, whose namespace is not disclosed.
            crate::agent_dispatch::validate_observer_call(observer.target())?;
            let payload = crate::agent_dispatch::guest_payload(observer.target(), payload);
            let action = action.map(|raw| parse_call_action(&raw)).transpose()?;
            let mut request = CallRequest::observer(&observer, payload)
                .timeout(Duration::from_millis(timeout_ms));
            if let Some(action) = action {
                request = request.action(action);
            }
            let answer = iii.call(request).await.map_err(|e| e.to_string())?;
            Ok(crate::agent_dispatch::without_person_only(
                observer.target(),
                answer,
            ))
        })
    }

    fn register(
        &self,
        fn_id: String,
        description: Option<String>,
        request_format: Option<Value>,
        response_format: Option<Value>,
        options: GuestFunctionOptions,
        handler: ProxyHandler,
    ) -> UnregisterFn {
        let desc = self.description_or_default(&description).to_string();
        // Without an explicit format the SDK auto-extracts the schema from
        // the handler's types — `Value → Value` here, i.e. "any", which is
        // exactly what `engine::functions::info` showed before these fields
        // existed. The builder calls below are the whole feature.
        let mut registration = RegisterFunction::new_async(move |req: Value| {
            let handler = handler.clone();
            async move { handler(req).await.map_err(Error::Handler) }
        })
        .description(desc);
        if let Some(schema) = request_format {
            registration = registration.request_format(schema);
        }
        if let Some(schema) = response_format {
            registration = registration.response_format(schema);
        }
        if let Some(schema) = options.args_format {
            registration = registration.args_format_value(schema);
        }
        if options.private {
            registration = registration.private();
        }
        let function_ref = self.iii.register_function(&fn_id, registration);
        Box::new(move || function_ref.unregister())
    }

    fn on_observer_added(&self, fn_id: String, hook: Option<ProxyHandler>) {
        self.set_hook(fn_id, HookMethod::ObserverAdded, hook);
    }

    fn on_observer_removed(&self, fn_id: String, hook: Option<ProxyHandler>) {
        self.set_hook(fn_id, HookMethod::ObserverRemoved, hook);
    }

    fn observe(&self, input: Value) -> BoxFuture<'static, Result<String, String>> {
        let observed = self.observe_now(input);
        Box::pin(async move {
            match observed {
                Ok(id) => Ok(id),
                Err((error, refused)) => {
                    if let Some(handle) = refused {
                        let _ = handle.dispose().await;
                    }
                    Err(error)
                }
            }
        })
    }

    fn dispose_observer(&self, observer_id: String) -> BoxFuture<'static, Result<(), String>> {
        let handle = self.handles.lock().unwrap().remove(&observer_id);
        Box::pin(async move {
            let handle = handle.ok_or_else(|| format!("no such observer: {observer_id}"))?;
            handle.dispose().await.map_err(|e| e.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Neither constructor touches the network — `IIIClient::new` only builds
    /// local state; `connect()` (not called here) is what spawns the
    /// background thread.
    fn engine() -> IIIEngine {
        IIIEngine::new(Arc::new(IIIClient::new("ws://127.0.0.1:1")))
    }

    #[test]
    fn new_keeps_node_engines_own_fallback_description() {
        let engine = engine();
        assert_eq!(engine.description_or_default(&None), DYNAMIC_DESC);
        assert!(
            DYNAMIC_DESC.contains("code-runner"),
            "the fallback must name this worker"
        );
    }

    /// An explicit description always wins over the fallback.
    #[test]
    fn an_explicit_description_overrides_the_fallback() {
        let engine = engine();
        let explicit = Some("what this actually does".to_string());
        assert_eq!(
            engine.description_or_default(&explicit),
            "what this actually does"
        );
    }

    /// The prelude sends the guest's action object as JSON text; both
    /// actions the SDK knows decode, and anything else is a clean error.
    #[test]
    fn parse_call_action_decodes_the_guest_action_object() {
        assert!(matches!(
            parse_call_action(r#"{"type":"void"}"#).unwrap(),
            CallAction::Void
        ));
        let action = parse_call_action(r#"{"type":"enqueue","queue":"payments"}"#).unwrap();
        assert!(matches!(action, CallAction::Enqueue { queue } if queue == "payments"));
    }

    #[test]
    fn parse_call_action_reports_malformed_input_cleanly() {
        for raw in ["not json", "void", r#"{"type":"later"}"#] {
            let err = parse_call_action(raw).unwrap_err();
            assert!(
                err.contains("invalid action"),
                "unhelpful error, got: {err}"
            );
        }
    }

    /// Every field the guest may set reaches the SDK observer; the guest's
    /// id is the id the handle carries.
    #[tokio::test]
    async fn a_guest_observer_becomes_an_sdk_observer_and_can_be_disposed() {
        let engine = engine();
        let id = engine
            .observe(json!({
                "source": {
                    "function_id": "state::on-changed",
                    "filters": { "input.key": { "$eq": "k" } },
                    "capture": ["output"],
                },
                "target": "app::react",
                "options": { "id": "app::watch", "max_in_flight": 1, "metadata": { "owner": "app" } },
            }))
            .await
            .unwrap();
        assert_eq!(id, "app::watch");

        engine.dispose_observer(id.clone()).await.unwrap();
        let err = engine.dispose_observer(id).await.unwrap_err();
        assert!(err.contains("no such observer"), "got {err}");
    }

    /// Everything `tracing` wrote while `f` ran, as plain text.
    fn with_logs<T>(f: impl FnOnce() -> T) -> (T, String) {
        #[derive(Clone, Default)]
        struct Sink(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Sink {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let sink = Sink::default();
        let writer = sink.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish();
        let out = tracing::subscriber::with_default(subscriber, f);
        let text = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
        (out, text)
    }

    fn guest(source: Value) -> GuestObserveInput {
        parse_guest_observe(json!({ "source": source, "target": "app::react" })).unwrap()
    }

    /// A guest's `deliver`, removed in 0.26, is refused with the 0.26 SDKs'
    /// message naming `capture`, before anything is sent: no handle is kept.
    #[tokio::test]
    async fn a_guest_deliver_is_refused_naming_capture() {
        let engine = engine();
        for raw in ["output", "input", "envelope"] {
            let err = engine
                .observe(json!({
                    "source": { "function_id": "state::on-changed", "deliver": raw },
                    "target": "app::react",
                }))
                .await
                .unwrap_err();
            assert!(
                err.contains("INVALID_ARGS")
                    && err.contains("`source.deliver` was removed")
                    && err.contains("`source.capture`"),
                "deliver {raw}: unexpected refusal {err:?}"
            );
        }
        assert!(engine.handles.lock().unwrap().is_empty());
    }

    /// The replacement the refusal names: a guest `capture` reaches the
    /// frame as `source.capture`, with no warning.
    #[test]
    fn a_guest_capture_is_forwarded_without_a_warning() {
        use iii_sdk::Capture;
        let input = guest(json!({
            "function_id": "state::on-changed",
            "capture": ["input", "output", "error", "caller", "metadata"],
        }));
        let ((source, _, _), logs) = with_logs(|| sdk_observe(input).unwrap());
        assert_eq!(
            source,
            Source::function("state::on-changed").capture([
                Capture::Input,
                Capture::Output,
                Capture::Error,
                Capture::Caller,
                Capture::Metadata,
            ])
        );
        assert!(!logs.contains("deprecated"), "unexpected warning: {logs}");

        let ((source, _, _), _) = with_logs(|| {
            sdk_observe(guest(json!({ "function_id": "a::b", "capture": [] }))).unwrap()
        });
        assert_eq!(source, Source::function("a::b").capture([]));
    }

    /// Prevents: a message that waits for the person's answer delivered to a
    /// target of a guest's before they give it.
    #[test]
    fn a_guest_observer_of_messages_gets_none_only_the_person_sees() {
        let kept = json!({ "input.origin.person_only": { "$ne": true } });
        let of = |source: Value| sdk_observe(guest(source)).unwrap().0;
        let added = "session::on-message-added";
        assert_eq!(
            of(json!({ "function_id": added })),
            Source::function(added).filters(kept.clone())
        );
        // Beside the guest's own, which can't take it back.
        let own = json!({ "input.origin.person_only": { "$eq": true } });
        assert_eq!(
            of(json!({ "function_id": added, "filters": own })),
            Source::function(added).filters(json!({ "$and": [own, kept] }))
        );
        let other = "session::on-status-changed";
        assert_eq!(of(json!({ "function_id": other })), Source::function(other));
    }

    /// The engine hands an observer what a read answers, entries and all.
    #[tokio::test]
    async fn a_guest_observes_no_read_of_a_conversations_entries() {
        for read in ["session::messages-tail", "session::get-message"] {
            let observed = engine().observe(json!({
                "source": { "function_id": read }, "target": "app::react",
            }));
            let error = observed.await.unwrap_err();
            assert!(error.contains(read), "{error}");
        }
    }

    /// A filter the SDK cannot parse is refused before anything is sent,
    /// and the refusal reaches the guest instead of a pending observer.
    #[tokio::test]
    async fn an_invalid_filter_is_refused_at_observe() {
        let engine = engine();
        let err = engine
            .observe(json!({
                "source": { "function_id": "state::on-changed", "filters": { "input.key": { "$nope": 1 } } },
                "target": "app::react",
                "options": { "id": "app::bad" },
            }))
            .await
            .unwrap_err();
        assert!(!err.is_empty());
        assert!(engine.handles.lock().unwrap().is_empty());
    }

    /// A second observe under an id the guest's first observer holds is
    /// refused before anything is sent; the first keeps the id and stays
    /// disposable.
    #[tokio::test]
    async fn an_observe_under_a_held_id_is_refused_and_the_holder_kept() {
        let engine = engine();
        let observe = || {
            engine.observe(json!({
                "source": { "function_id": "state::on-changed" },
                "target": "app::react",
                "options": { "id": "app::held" },
            }))
        };
        assert_eq!(observe().await.unwrap(), "app::held");
        let err = observe().await.unwrap_err();
        assert!(
            err.contains("observer id already in use: app::held"),
            "got {err}"
        );
        engine.dispose_observer("app::held".into()).await.unwrap();
    }

    /// A call through an observer this engine never saw arrive fails with
    /// the engine's own code, without reaching the transport.
    #[tokio::test]
    async fn a_call_through_an_unknown_observer_is_not_found() {
        let err = engine()
            .call_observer("obs-1".into(), json!({}), 1_000, None)
            .await
            .unwrap_err();
        assert!(err.contains("OBSERVER_NOT_FOUND"), "got {err}");
    }

    /// The hook table tracks what the guest set: the first hook of an id
    /// installs it, the last one cleared removes it.
    #[test]
    fn guest_hooks_are_tracked_until_both_are_cleared() {
        let engine = engine();
        let hook: ProxyHandler = Arc::new(|_| Box::pin(async { Ok(json!(null)) }));
        engine.on_observer_added("app::x".into(), Some(hook.clone()));
        engine.on_observer_removed("app::x".into(), Some(hook));
        assert!(engine.hooks.lock().unwrap().contains_key("app::x"));

        engine.on_observer_added("app::x".into(), None);
        assert!(engine.hooks.lock().unwrap().contains_key("app::x"));
        engine.on_observer_removed("app::x".into(), None);
        assert!(engine.hooks.lock().unwrap().is_empty());

        // Clearing what was never set leaves nothing behind.
        engine.on_observer_added("app::y".into(), None);
        assert!(engine.hooks.lock().unwrap().is_empty());
    }
}
