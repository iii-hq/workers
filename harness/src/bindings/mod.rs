//! Observer bindings — the durable record behind every agent-created
//! observer (architecture/observer-bindings.md).
//!
//! The engine's observer holds what is observed, the target, and a metadata
//! sidecar; nothing about an owner, a lifecycle the harness counts, or a
//! frozen capability. Everything the harness needs at fire time therefore
//! lives HERE, keyed by the binding id, which is also the observer's id. The
//! observer's metadata carries only `{"__binding": "<id>"}` — a pointer, not
//! a payload. Nothing an agent can smuggle into metadata is read back.
//!
//! The record is durable (state worker, `harness_binding` scope) because the
//! engine's observers are not: they belong to the harness connection, so a
//! harness or engine restart loses them, and the boot pass re-creates every
//! surviving binding's observer from this store. So does a harness away past
//! the engine's grace period, once it is back ([`crate::observers`]).

pub mod brake;
pub mod compose;
pub mod expiry;
pub mod filters;
pub mod gc;
pub mod migrate;
mod store;
pub mod turn_ends;

pub use store::{
    AttachOutcome, BindingStore, ClaimOutcome, MAX_BINDINGS_PER_SESSION, ReserveOutcome,
};

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::protocol::CallRequest;
use iii_sdk::{Capture, ObserverHandle, ObserverOptions, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::types::turn::{AtMost, FunctionPolicy, TurnRecord};

/// Added to a binding's remaining lifetime when it becomes the observer's
/// `expires_in` backstop: the harness's own deadline timer retires the
/// binding first and tells the owner; the engine's expiry only catches an
/// observer the harness lost track of.
const EXPIRY_BACKSTOP_GRACE: Duration = Duration::from_secs(60);

/// Live observer handles of this process's bindings, keyed by binding id
/// (which is also the observer id). Disposing goes THROUGH the handle so the
/// SDK's reconnect replay forgets the observer too.
#[derive(Clone, Default)]
pub struct ObserverHandles(Arc<Mutex<HashMap<String, ObserverHandle>>>);

impl ObserverHandles {
    pub fn insert(&self, binding_id: String, handle: ObserverHandle) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(binding_id, handle);
    }

    pub fn remove(&self, binding_id: &str) -> Option<ObserverHandle> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(binding_id)
    }

    pub fn get(&self, binding_id: &str) -> Option<ObserverHandle> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(binding_id)
            .cloned()
    }

    pub fn contains(&self, binding_id: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(binding_id)
    }
}

/// Bindings with a [`gc::observe_again`] task running, and whether another
/// pass was asked for meanwhile: one task per binding, however many sweeps
/// and disposals ask, so none pile up behind the topology lock.
#[derive(Clone, Default)]
pub struct ObservingAgain(Arc<Mutex<HashMap<String, bool>>>);

impl ObservingAgain {
    /// Whether to start a task for `binding_id`; a running one passes once more.
    pub fn start(&self, binding_id: &str) -> bool {
        let mut running = self.0.lock().unwrap_or_else(|p| p.into_inner());
        match running.get_mut(binding_id) {
            Some(again) => {
                *again = true;
                false
            }
            None => {
                running.insert(binding_id.to_string(), false);
                true
            }
        }
    }

    /// After a pass: whether one more was asked for; otherwise the task ends.
    pub fn pass_again(&self, binding_id: &str) -> bool {
        let mut running = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if running.get(binding_id) == Some(&true) {
            running.insert(binding_id.to_string(), false);
            return true;
        }
        running.remove(binding_id);
        false
    }
}

/// Create the binding's observer: its source, the delivery hop as target, the
/// binding id as observer id and `__binding` sidecar, and the lifecycle
/// deadline as a backstop. The handle is kept in [`Deps::observer_handles`].
/// When the engine disposes the observer while the harness is away, the
/// binding is observed again from its record ([`gc::observe_again`]).
/// `None` for a binding without a source.
pub fn observe_binding(deps: &Deps, binding: &Binding) -> Option<ObserverHandle> {
    let source = binding.source.as_ref()?;
    let mut options = ObserverOptions::default()
        .id(binding.id.clone())
        .metadata(json!({ "__binding": binding.id }));
    if let Some(at) = binding.lifecycle.expires_at {
        let remaining = at - crate::types::message::AgentMessage::now_ms();
        if remaining > 0 {
            options =
                options.expires_in(Duration::from_millis(remaining as u64) + EXPIRY_BACKSTOP_GRACE);
        }
    }
    let handle = deps.iii.observe_with(
        source.to_source(),
        crate::functions::observer_deliver::DELIVER_ID,
        options,
    );
    let (again, binding_id) = (deps.clone(), binding.id.clone());
    crate::observers::when_disposed_while_away(&handle, move || {
        gc::spawn_observe_again(&again, &binding_id);
    });
    deps.observer_handles
        .insert(binding.id.clone(), handle.clone());
    Some(handle)
}

/// Dispose a binding's observer; `true` when it is gone. Through this
/// process's handle when it holds one, else through
/// `engine::observers::dispose` (an observer created before the last restart
/// that the boot pass has not re-created yet).
pub async fn dispose_observer(deps: &Deps, binding_id: &str) -> bool {
    if let Some(handle) = deps.observer_handles.remove(binding_id) {
        return match handle.dispose().await {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(binding = %binding_id, %error, "observer dispose failed");
                false
            }
        };
    }
    dispose_engine_observer(deps, binding_id).await
}

/// Dispose the observer the engine holds under `binding_id`, whichever
/// connection created it; `true` when it is gone.
async fn dispose_engine_observer(deps: &Deps, binding_id: &str) -> bool {
    let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
    match deps
        .iii
        .call(CallRequest {
            function_id: OBSERVERS_DISPOSE_ID.to_string(),
            payload: json!({ "id": binding_id }),
            action: None,
            timeout_ms: Some(timeout_ms),
        })
        .await
    {
        Ok(_) => true,
        Err(error) => {
            tracing::warn!(binding = %binding_id, %error, "engine observer dispose failed");
            false
        }
    }
}

/// The engine builtin that disposes an observer by id.
pub const OBSERVERS_DISPOSE_ID: &str = "engine::observers::dispose";

/// What a binding observes: the source half of its observer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceSpec {
    /// The observed function.
    pub function_id: String,
    /// Where the observed function is hosted; unset resolves like a call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Args for the worker that hosts the function.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
    /// Which calls reach the binding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<Value>,
}

impl SourceSpec {
    /// The observer's source. It captures the call's metadata too, beside the
    /// default parts: delivery reads the session stamp there. Its filters are
    /// the part the engine compares ([`filters::engines`]).
    pub fn to_source(&self) -> Source {
        let mut source = Source::function(self.function_id.clone()).capture([
            Capture::Input,
            Capture::Output,
            Capture::Caller,
            Capture::Metadata,
        ]);
        if let Some(namespace) = &self.namespace {
            source = source.namespace(namespace.clone());
        }
        if let Some(args) = &self.args {
            source = source.args(args.clone());
        }
        if let Some(filters) = &self.filters {
            source = source.filters(filters::engines(filters).into_owned());
        }
        source
    }

    /// The `$eq` value of a top-level filter on `path` (`input.scope`).
    pub fn filter_eq(&self, path: &str) -> Option<&Value> {
        self.filters.as_ref()?.get(path)?.get("$eq")
    }
}

/// An active observer that notifies its session: a one-shot self-delivery
/// binding whose record still exists, claimed or not. Which of the session's
/// turns it parks is [`parks_turn`]. A record whose claimer died is retired
/// by the binding pass (`expiry::sweep`).
pub fn is_active_observer(binding: &Binding, _now_ms: i64) -> bool {
    // Deliberately NOT gated on `is_exhausted`: a past-deadline unfired observer
    // still OWES its owner the expiry notice (bindings::expiry). Retirement
    // deletes the record before notifying, so the flag flips exactly when
    // the notice is on its way — checking the clock here instead opened a
    // window (then a sweep interval) where the session looked quietly
    // terminal while the notice was still coming (live-caught by the
    // `subagent_validation_failure` e2e: the suite finalized in that window
    // and the notice was lost with the teardown).
    binding.lifecycle.once
        && binding.target.function_id == crate::functions::SEND_ID
        // A failures-only child report is a conditional notice: the parent waits on its own observer.
        && crate::child_report::mode(binding) != Some(crate::child_report::Mode::Failures)
}

/// Whether `binding` parks the session's turn created at `turn_created_at`. An
/// unclaimed observer parks every turn; a claimed one only a turn that predates the
/// claim, because its delivery seeds or steers a later one, which consumes it,
/// and not a turn that took it itself (`fired_observers`).
pub fn parks_turn(binding: &Binding, turn_created_at: i64, fired_observers: &[String]) -> bool {
    is_active_observer(binding, 0)
        && (binding.fires == 0
            || (binding.claimed_at.is_some_and(|at| turn_created_at < at)
                && !fired_observers.contains(&binding.id)))
}

/// Record on `turn` that it took the message delivered as `entry_id` with
/// `origin`, when that message is an observer's notification: the turn consumes it whether
/// or not the claimed record is gone yet (see [`parks_turn`]). True when the
/// observer was new to the turn.
pub fn note_fired_observer(turn: &mut TurnRecord, entry_id: &str, origin: Option<&Value>) -> bool {
    let Some(binding) = origin
        .and_then(|o| o["binding"].as_str())
        .filter(|_| entry_id.starts_with("e_fire_"))
    else {
        return false;
    };
    if turn.fired_observers.iter().any(|id| id == binding) {
        return false;
    }
    turn.fired_observers.push(binding.to_string());
    true
}

/// Whether the session's turn created at `turn_created_at` is parked on an
/// observer that has not yet seeded it — a one-shot binding that delivers back
/// into the session itself. A turn completing while the session is observing
/// is NOT terminal: the run continues when the observer fires.
///
/// Reads the durable store, not an in-memory flag: the flag did not survive a
/// harness restart, so every parked session came back looking terminal.
pub async fn session_observing(deps: &Deps, turn: &TurnRecord) -> bool {
    match deps.bindings().await.list_for_owner(&turn.session_id).await {
        Ok(bindings) => bindings
            .iter()
            .any(|b| parks_turn(b, turn.created_at, &turn.fired_observers)),
        // Fail CLOSED on an unreadable store: reporting "not observing" would mark a
        // parked run terminal and finalize an exchange that is still going.
        Err(_) => true,
    }
}

/// One active observer as `harness::status` reports it — enough for a console or a
/// poller to say "parked on state operation_meta/status since T, deadline T2"
/// instead of showing a session that just looks quietly done.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ActiveObserver {
    pub observer_id: String,
    /// The observed function and the observer's args and filters. Absent on
    /// records without a source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filters: Option<Value>,
    pub created_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

/// The session's active observers that park `turn`, in detail. `None` when the
/// store is unreadable — callers deciding terminality must fail closed on it,
/// exactly like [`session_observing`] does.
pub async fn active_observers(deps: &Deps, turn: &TurnRecord) -> Option<Vec<ActiveObserver>> {
    let bindings = deps
        .bindings()
        .await
        .list_for_owner(&turn.session_id)
        .await
        .ok()?;
    Some(
        bindings
            .iter()
            .filter(|b| parks_turn(b, turn.created_at, &turn.fired_observers))
            .map(|b| ActiveObserver {
                observer_id: b.id.clone(),
                function_id: b.source.as_ref().map(|s| s.function_id.clone()),
                args: b.source.as_ref().and_then(|s| s.args.clone()),
                filters: b.source.as_ref().and_then(|s| s.filters.clone()),
                created_at: b.created_at,
                expires_at: b.lifecycle.expires_at,
            })
            .collect(),
    )
}

/// Who registered a binding. The session is the unregister-ownership check and
/// the delivery destination for an observer that notifies; the root is console nesting.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnerScope {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_session_id: Option<String>,
}

/// What a delivery dispatches. `function_id` is any iii function —
/// `harness::send` for an observer that notifies the session, anything else for a mechanical reaction.
/// Strict: an unknown key (sub-agent fields such as `task`) is refused when
/// the agent observes, never silently dropped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BindingTarget {
    pub function_id: String,
    /// Payload template; the delivered event is injected into it at
    /// `event_into`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    /// JSON pointer where the event lands inside the payload (default
    /// `/event`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_into: Option<String>,
}

impl BindingTarget {
    pub fn new(function_id: impl Into<String>) -> Self {
        Self {
            function_id: function_id.into(),
            payload: None,
            event_into: None,
        }
    }

    pub const DEFAULT_EVENT_INTO: &'static str = "/event";

    pub fn event_pointer(&self) -> &str {
        self.event_into
            .as_deref()
            .unwrap_or(Self::DEFAULT_EVENT_INTO)
    }
}

/// One declared condition. Evaluated at fire time with the typed decision
/// contract; ordinary iii functions, so a barrier or a claim is just a
/// function someone wrote.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
pub struct ConditionSpec {
    pub function_id: String,
    /// Passed to the condition function AS its `condition_config`: give its
    /// fields (e.g. `id`, `expect`) directly, not wrapped in `condition_config`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Value>,
}

/// When a binding stops. `once` retires it after the first DELIVERED fire (a
/// skipped one does not consume it); `max_fires` is a lifetime budget;
/// `expires_at` a wall-clock deadline.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Lifecycle {
    #[serde(default)]
    pub once: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fires: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    /// The binding id, which is also its observer's id.
    pub id: String,
    /// The observer's id once this process created it. `None` for the window
    /// between the local insert and the observe call. Records written before
    /// 0.26 name it `trigger_id`; the boot pass rewrites them.
    #[serde(default, alias = "trigger_id", skip_serializing_if = "Option::is_none")]
    pub observer_id: Option<String>,
    /// What the binding observes. Absent only on records the boot pass has
    /// not translated yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceSpec>,
    pub owner: OwnerScope,
    pub target: BindingTarget,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<ConditionSpec>,
    #[serde(default)]
    pub lifecycle: Lifecycle,
    /// The registrant's dispatch policy, FROZEN at registration. A fired call
    /// is checked against this, not against the owner's current policy — which
    /// may have widened since, and a binding must not gain reach because its
    /// owner did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability: Option<FunctionPolicy>,
    /// Canonicalised registration request; a same-session re-registration with
    /// an equal key returns the standing binding instead of wiring a twin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dedup_key: Option<Value>,
    #[serde(default)]
    pub fires: u64,
    /// When the last fire was claimed (`BindingStore::claim_fire`): orders a
    /// claimed observer against its session's turns, see [`parks_turn`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_at: Option<i64>,
    /// What a standing rule has counted against itself. Absent on every other
    /// binding, and on a rule that never fired.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brake: Option<brake::Brake>,
    /// What the turns it wakes may do without asking: that of the turn it was
    /// made in. See [`Self::limits_to`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_most: Option<AtMost>,
    /// How far its condition is on the way to the next delivery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<crate::conditions::Progress>,
    /// Absent on the harness's own bindings and on records of an older one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_by: Option<MadeBy>,
    pub created_at: i64,
}

/// Where the call that made an observer came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MadeBy {
    /// The session's agent, in a turn.
    Agent,
    /// A direct call of `harness::observe`: an app, a worker, code or another
    /// harness.
    Client,
}

impl Binding {
    /// User-facing event text declared at registration time. It lives in the
    /// canonical request so active rows, retirement records, and fires all
    /// describe the same event without interpreting source-specific args.
    pub fn event_action(&self) -> Option<&str> {
        self.dedup_key
            .as_ref()
            .and_then(|key| key.get("action"))
            .and_then(Value::as_str)
            .filter(|action| !action.trim().is_empty())
    }

    /// What the user asked for, as the agent passed it when it observed. Kept
    /// in the canonical request like [`Self::event_action`].
    pub fn rule(&self) -> Option<&str> {
        self.dedup_key
            .as_ref()
            .and_then(|key| key.get("rule")?.get("text"))
            .and_then(Value::as_str)
            .filter(|rule| !rule.trim().is_empty())
    }

    /// Whether it collects what comes too fast ([`brake`]): an observer that
    /// notifies again and again and either asked for it or carries a rule. A
    /// call target costs no turn, and a clock ticks as often as it was told to.
    pub fn has_brake(&self) -> bool {
        let clock = self.source.as_ref().is_some_and(|source| {
            matches!(
                source.function_id.as_str(),
                "cron::on-tick" | crate::timer::ON_TIMER_FN
            )
        });
        let collect = self.dedup_key.as_ref().and_then(|key| key.get("collect"));
        (self.rule().is_some() || collect == Some(&Value::Bool(true)))
            && !clock
            && !self.lifecycle.once
            && self.target.function_id == crate::functions::SEND_ID
    }

    /// What the turns this binding wakes may do without asking. A rule's turns
    /// ask, and so do those that another session's end starts.
    pub fn limits_to(&self) -> Option<AtMost> {
        let source = self.source.as_ref().map(|s| s.function_id.as_str());
        let asks = self.rule().is_some() || source == Some(crate::finished::ON_SESSION_FINISHED_FN);
        AtMost::stricter(self.at_most, asks.then_some(AtMost::Ask))
    }

    /// Whether the brake stopped it.
    pub fn is_stopped(&self) -> bool {
        self.brake.as_ref().is_some_and(|b| b.stopped.is_some())
    }

    /// What the agent settled for the rule when it observed.
    pub fn rule_how(&self) -> Option<&str> {
        self.dedup_key.as_ref()?.get("rule")?.get("how")?.as_str()
    }

    /// Whether the lifecycle is spent after `fires` deliveries.
    pub fn is_exhausted(&self, now_ms: i64) -> bool {
        self.is_spent() || matches!(self.lifecycle.expires_at, Some(at) if now_ms >= at)
    }

    /// Whether DELIVERED fires used up the fire budget (`once` consumed, or
    /// `max_fires` reached). The delivery that claimed the last slot owns
    /// retiring the binding and its one `observer_fired` record; any other
    /// attempt that finds it spent is a duplicate (the same event arriving
    /// by a second path), never a user-visible outcome of its own.
    pub fn is_spent(&self) -> bool {
        (self.lifecycle.once && self.fires >= 1)
            || self
                .lifecycle
                .max_fires
                .is_some_and(|max| self.fires >= max)
    }

    /// Whether THIS delivery is the last one the lifecycle allows, so the
    /// caller retires the binding in the same pass that dispatches it.
    pub fn retires_after_fire(&self, fires_after: u64) -> bool {
        if self.lifecycle.once {
            return fires_after >= 1;
        }
        matches!(self.lifecycle.max_fires, Some(max) if fires_after >= max)
    }

    /// The `(scope, key)` a `state::on-changed` binding watches, from its
    /// `$eq` filters on `input.scope` / `input.key`.
    pub fn state_watch(&self) -> (Option<&str>, Option<&str>) {
        match self.source.as_ref() {
            Some(source) if source.function_id == STATE_ON_CHANGED_FN => (
                source.filter_eq("input.scope").and_then(Value::as_str),
                source.filter_eq("input.key").and_then(Value::as_str),
            ),
            _ => (None, None),
        }
    }

    /// `function_id` with its args and filters, for owner-facing text.
    pub fn source_text(&self) -> Option<String> {
        let source = self.source.as_ref()?;
        let mut text = format!("`{}`", source.function_id);
        if let Some(args) = &source.args {
            text.push_str(&format!(" args {args}"));
        }
        if let Some(filters) = &source.filters {
            text.push_str(&format!(" filters {filters}"));
        }
        Some(text)
    }
}

/// A provider is never a source: the router makes every session's model call
/// to it as its own call, transcript and all, so no session stamp tells the
/// calls apart.
pub fn is_unobservable_source(function_id: &str) -> bool {
    function_id.starts_with("provider::")
}

/// The state worker's change event.
pub const STATE_ON_CHANGED_FN: &str = "state::on-changed";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn re_observe_requests_during_a_pass_coalesce_into_one_more_pass() {
        let again = ObservingAgain::default();
        assert!(again.start("b"));
        assert!(!again.start("b"));
        assert!(!again.start("b"));
        assert!(again.pass_again("b"));
        assert!(!again.pass_again("b"));
        assert!(
            again.start("b"),
            "a request after the task ended starts a new one"
        );
    }

    fn binding() -> Binding {
        Binding {
            id: "sub_1".into(),
            observer_id: None,
            source: None,
            owner: OwnerScope {
                session_id: "s1".into(),
                root_session_id: None,
            },
            target: BindingTarget::new("harness::send"),
            conditions: vec![],
            lifecycle: Lifecycle::default(),
            capability: None,
            dedup_key: None,
            fires: 0,
            claimed_at: None,
            brake: None,
            progress: None,
            made_by: None,
            at_most: None,
            created_at: 0,
        }
    }

    /// The engine compares the call as it was made. From which of its observers
    /// fire, an agent would read a value letter by letter.
    #[test]
    fn the_engine_gets_no_filter_that_reads_a_value() {
        let source = |filters: Value| {
            let spec = SourceSpec {
                function_id: "shop::on-sale".into(),
                namespace: None,
                args: None,
                filters: Some(filters),
            };
            spec.to_source()
        };
        let known = json!({ "output.status": { "$eq": "paid" } });
        let sent = |filters: &Value| source(Value::Null).filters(filters.clone());
        assert_eq!(source(known.clone()), sent(&known));
        let guess = json!({ "output.status": { "$eq": "paid" }, "output.key": { "$gte": "qy" } });
        // Only that there is something to compare.
        let mut there = known.clone();
        there["output.key"] = json!({ "$exists": true });
        assert_eq!(source(guess), sent(&there));
    }

    /// A binding's observer captures the call metadata, where delivery reads
    /// the session stamp, beside the default parts.
    #[test]
    fn a_binding_source_captures_the_call_metadata() {
        let spec = SourceSpec {
            function_id: "coder::read-file".into(),
            namespace: None,
            args: None,
            filters: None,
        };
        assert_eq!(
            spec.to_source(),
            Source::function("coder::read-file").capture([
                Capture::Input,
                Capture::Output,
                Capture::Caller,
                Capture::Metadata,
            ])
        );
    }

    #[test]
    fn event_pointer_defaults_to_slash_event() {
        let mut t = BindingTarget::new("state::set");
        assert_eq!(t.event_pointer(), "/event");
        t.event_into = Some("/value".into());
        assert_eq!(t.event_pointer(), "/value");
    }

    #[test]
    fn event_action_reads_the_registration_request() {
        let mut b = binding();
        b.dedup_key = Some(json!({
            "function_id": "explorer::on-message",
            "action": "new Explorer message received"
        }));
        assert_eq!(b.event_action(), Some("new Explorer message received"));
        b.dedup_key.as_mut().unwrap()["action"] = json!(7);
        assert_eq!(b.event_action(), None);
    }

    #[test]
    fn once_is_exhausted_by_its_first_delivered_fire() {
        let mut b = binding();
        b.lifecycle.once = true;
        assert!(!b.is_exhausted(0));
        assert!(b.retires_after_fire(1));
        b.fires = 1;
        assert!(b.is_exhausted(0));
    }

    #[test]
    fn max_fires_is_a_lifetime_budget() {
        let mut b = binding();
        b.lifecycle.max_fires = Some(3);
        b.fires = 2;
        assert!(!b.is_exhausted(0));
        assert!(!b.retires_after_fire(2));
        assert!(b.retires_after_fire(3));
        b.fires = 3;
        assert!(b.is_exhausted(0));
    }

    #[test]
    fn a_deadline_exhausts_a_standing_binding() {
        let mut b = binding();
        b.lifecycle.expires_at = Some(100);
        assert!(!b.is_exhausted(99));
        assert!(b.is_exhausted(100));
        // A standing binding with no deadline never exhausts on time.
        let plain = binding();
        assert!(!plain.is_exhausted(i64::MAX));
    }

    /// The parked-forever hole: before observer expiry, an expired never-fired
    /// observer still counted as "observing", so lifecycle on an observer protected
    /// nothing — the session stayed non-terminal next to a deadline that had
    /// already passed.
    #[test]
    fn an_expired_observer_stays_active_until_its_retirement_deletes_it() {
        let mut b = binding();
        b.lifecycle.once = true;
        assert!(
            is_active_observer(&b, 0),
            "a live once-observer parks its session"
        );
        b.lifecycle.expires_at = Some(100);
        assert!(is_active_observer(&b, 99));
        // Past the deadline the observer cannot FIRE — but the owner is still
        // owed the expiry notice, so the session must keep reporting an
        // active observer until retirement deletes the record (and delivers the
        // notice). Flipping on the clock opened a window where a parked
        // session looked quietly terminal.
        assert!(
            is_active_observer(&b, 100),
            "the expiry notice is still owed; the session is still parked"
        );
        // A claimed observer stays active while its record exists: the delivery
        // seeds the notified turn before `retire` deletes it, and a session that
        // read as unparked in between was settled on by its pollers.
        let mut claimed = binding();
        claimed.lifecycle.once = true;
        claimed.fires = 1;
        assert!(
            is_active_observer(&claimed, 0),
            "a claimed observer parks its session until retirement deletes it"
        );
        // A call target never parks the session.
        let mut call = binding();
        call.lifecycle.once = true;
        call.target = BindingTarget::new("state::set");
        assert!(!is_active_observer(&call, 0));
        // A standing notify (once: false) is not a park either.
        assert!(!is_active_observer(&binding(), 0));
    }

    /// A claimed observer's delivery seeds or steers a turn created after the
    /// claim; that turn and every later one must not wait on it again, or the
    /// notified turn finalizes non-terminally while the record lingers.
    #[test]
    fn a_claimed_observer_parks_only_the_turns_that_predate_its_claim() {
        let mut unclaimed = binding();
        unclaimed.lifecycle.once = true;
        assert!(
            parks_turn(&unclaimed, i64::MAX, &[]),
            "an unclaimed observer parks every turn"
        );

        let mut claimed = unclaimed.clone();
        claimed.fires = 1;
        claimed.claimed_at = Some(100);
        assert!(
            parks_turn(&claimed, 99, &[]),
            "the parked turn keeps waiting while its notification is delivered"
        );
        assert!(
            !parks_turn(&claimed, 100, &[]),
            "the turn seeded in the claim's millisecond is the notified one"
        );
        assert!(!parks_turn(&claimed, 101, &[]));
        assert!(
            !parks_turn(&claimed, 99, &[claimed.id.clone()]),
            "a turn that drained the notification from its queue took it"
        );
        assert!(
            parks_turn(&unclaimed, 99, &[unclaimed.id.clone()]),
            "an unfired observer still owes its fire"
        );

        claimed.claimed_at = None;
        assert!(
            !parks_turn(&claimed, 0, &[]),
            "a claim without a time counts as consumed"
        );

        let mut call = unclaimed.clone();
        call.target = BindingTarget::new("state::set");
        assert!(!parks_turn(&call, 0, &[]));
    }

    #[test]
    fn state_watch_reads_the_eq_filters_of_a_state_source() {
        let mut b = binding();
        assert_eq!(b.state_watch(), (None, None), "no source, no watch");
        b.source = Some(SourceSpec {
            function_id: STATE_ON_CHANGED_FN.into(),
            namespace: None,
            args: None,
            filters: Some(json!({
                "input.scope": { "$eq": "run" },
                "input.key": { "$eq": "go" },
            })),
        });
        assert_eq!(b.state_watch(), (Some("run"), Some("go")));
        b.source.as_mut().unwrap().function_id = "database::on-row-changed".into();
        assert_eq!(
            b.state_watch(),
            (None, None),
            "only a state source watches a key"
        );
    }

    #[test]
    fn records_written_before_observers_still_read() {
        let stored = json!({
            "id": "sub_1",
            "trigger_id": "sdk:sub_1",
            "owner": { "session_id": "s1" },
            "target": { "function_id": "harness::send" },
            "causation": { "depth": 0 },
            "dedup_key": { "trigger_type": "state", "config": { "scope": "run" } },
            "created_at": 0
        });
        let b: Binding = serde_json::from_value(stored).unwrap();
        assert_eq!(b.observer_id.as_deref(), Some("sdk:sub_1"));
        assert!(b.source.is_none(), "the boot pass translates the source");
    }

    #[test]
    fn a_failures_only_child_report_parks_no_turn() {
        use crate::child_report::{Mode, tests::report_binding};
        let all = report_binding("cr_a", "p", "c", Mode::All);
        let failures = report_binding("cr_f", "p", "c", Mode::Failures);
        assert!(is_active_observer(&all, 0) && parks_turn(&all, 0, &[]));
        assert!(!is_active_observer(&failures, 0) && !parks_turn(&failures, 0, &[]));
        assert!(!expiry::is_unfired_observer(&failures));
        assert!(expiry::is_unfired_observer(&all));
    }

    #[test]
    fn a_child_report_is_observable() {
        use crate::child_report::{Mode, tests::report_binding};
        let report = report_binding("cr_a", "p", "c", Mode::All);
        let source = report.source.as_ref().expect("a report has a source");
        let filters = json!({
            "input.session_id": { "$eq": "c" },
            "input.parent_session_id": { "$eq": "p" },
        });
        assert_eq!(
            source.to_source(),
            Source::function(crate::child_report::SOURCE_ID)
                .capture([
                    Capture::Input,
                    Capture::Output,
                    Capture::Caller,
                    Capture::Metadata
                ])
                .args(source.args.clone().unwrap())
                .filters(filters)
        );
    }

    #[test]
    fn record_round_trips_through_json() {
        let mut b = binding();
        b.conditions = vec![ConditionSpec {
            function_id: "state::barrier".into(),
            config: Some(json!({ "expect": 3 })),
        }];
        b.target.payload = Some(json!({ "message": "go" }));
        let v = serde_json::to_value(&b).unwrap();
        let back: Binding = serde_json::from_value(v).unwrap();
        assert_eq!(back.conditions, b.conditions);
        assert_eq!(back.target, b.target);
    }
}
