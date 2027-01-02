//! `harness::observe` / `harness::unobserve` — the agent's observe surface
//! (harness.md § Subscriptions). An agent observes a function and is notified
//! with what it returns, or has a plain function called with it, instead of
//! polling. The harness intercepts both calls (see [`invoke`]) so the trusted
//! owning session is injected and teardown stays owner-checked — the agent
//! can never supply those. Every observe becomes a durable binding whose
//! delivery either notifies the owner session or calls a plain,
//! policy-checked function. A binding never starts an agent: `harness::spawn`
//! is not a target, and spawning is a direct call the owner makes on its own
//! turn.
//!
//! The harness creates the binding's observer itself, over its own
//! connection ([`crate::bindings::observe_binding`]): the observed function
//! with the agent's args and filters, `harness::observer::deliver` as the
//! target, the binding id as the observer id and its `__binding` metadata.
//! The source namespace is resolved here, home-first: the harness's own
//! namespace, then `default`, then Compose's, wherever the function is hosted
//! — an observer of a function in another namespace would stay `pending`
//! forever (MOT: console-04e02cb7 postmortem, `fires: 0` while the watched
//! state key was written). Observers belong to the harness connection, so the
//! durable thing is the binding record: startup re-creates every surviving
//! binding's observer from the store ([`crate::bindings::gc::run`]).

use std::time::Duration;

use iii_sdk::protocol::CallRequest;
use iii_sdk::{ObserverHandle, ObserverOptions, ObserverState, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bindings::{
    Binding, BindingTarget, ConditionSpec, Lifecycle, MadeBy, OwnerScope, ReserveOutcome,
    STATE_ON_CHANGED_FN, SourceSpec,
};
use crate::call::{self, ResultData};
use crate::clients::EngineClient;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::policy::CompiledPolicy;
use crate::stack::boxed;
use crate::subscriptions;
use crate::types::content::ContentBlock;
use crate::types::model::AgentFunction;
use crate::types::turn::{AtMost, TurnRecord};

/// The agent function that observes a function for the calling session. The
/// harness intercepts it so it can stamp the trusted session and aim the
/// observer at the harness delivery hop.
pub const OBSERVE_ID: &str = "harness::observe";

/// The agent function that removes an observer the calling session created. The
/// harness intercepts it so it resolves the caller's binding, enforces
/// ownership, and disposes the observer.
pub const UNOBSERVE_ID: &str = "harness::unobserve";

/// Side-effect-free "what would the gate decide" probe. Absent when the
/// project has no approval worker, or its worker is away — see
/// [`approval_allows_unattended`].
const APPROVAL_EVALUATE_ID: &str = "approval::evaluate";

/// Compose reports each operation's progress as calls of this function, in
/// the supervisor namespace rather than the project namespace where the
/// harness worker runs.
pub const COMPOSE_PROGRESS_FN: &str = "compose::on-operation-progress";
const COMPOSE_NAMESPACE_ENV: &str = "III_COMPOSE_NAMESPACE";

/// The cron worker's tick: recurring by definition.
const CRON_ON_TICK_FN: &str = "cron::on-tick";

/// The engine builtin that reports where a function is hosted.
const FUNCTIONS_INFO_ID: &str = "engine::functions::info";

/// How long `harness::observe` waits for its observer to become active, so a
/// refusal (`INVALID_ARGS`, `FORBIDDEN`, `NOT_OBSERVABLE`, a rejection by the
/// function's worker) reaches the agent. An observer still `pending` after
/// it is waiting for its function's worker and activates on its own.
const OBSERVE_READY_WAIT: Duration = Duration::from_secs(5);

/// How long a one-shot observer with no `target` and no `lifecycle.expires_in_ms` waits; see
/// [`default_observer_deadline`].
const DEFAULT_OBSERVER_EXPIRY_MS: i64 = 600_000;

/// Agent-facing observe contract.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(rename = "ObserveArgs")]
pub struct ObserveRequest {
    /// The function to observe: `state::on-changed`, `cron::on-tick`,
    /// `harness::on-timer`, `database::on-row-changed`, or any other
    /// function you may call without asking. What it returns is the event.
    pub function_id: String,
    /// Where the function is hosted; omitted: this harness's namespace, then
    /// `default`, then Compose's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Args for the worker that hosts the function, a JSON object; its
    /// description says which it takes: cron `{ "expression" }`, database
    /// `{ "db", "table"?, "ops"? }`, `harness::on-timer` `{ "in_ms" }` or
    /// `{ "at" }` (epoch ms). Omit for a function that takes none.
    // Published as an object so call reconciliation parses a stringified one
    // like it does `conditions` and `lifecycle`.
    #[serde(default)]
    #[schemars(with = "Option<serde_json::Map<String, Value>>")]
    pub args: Value,
    /// Which calls reach this observer, a JSON object of explicit operators
    /// on the call's fields: `{ "input.scope": { "$eq": "run" } }`. They
    /// compare what you may read: a private value is `[private]` to them.
    #[serde(default)]
    #[schemars(with = "Option<serde_json::Map<String, Value>>")]
    pub filters: Value,
    /// A short human label echoed back in the notification text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// User-facing text saying what happened, shown with each delivery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// What the user asked for, when this observer carries it out: a standing
    /// rule ("every time the build fails, look why") or something to do once
    /// ("after it is merged, publish it"). Only when they asked for it. It
    /// holds in this session only. Give a standing one an end, 30 days when the
    /// user names none, and tell them what you set up and until when. When no
    /// function tells of what they mean, say so instead of promising to watch
    /// for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<Rule>,
    /// For an observer that notifies again and again: deliver the first event
    /// at once and what comes right after it together, as
    /// `{ collected, events }`. On by itself with a `rule`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collect: bool,
    /// Remove the observer after its first delivery; defaults to true for a
    /// notifying observer (no `target`) and `harness::on-timer`, false for a call target and
    /// `cron::on-tick`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub once: Option<bool>,
    /// The function called with each event: `{ function_id, payload?,
    /// event_into? }` — the fixed payload and the JSON pointer where the
    /// event is injected into it (default `/event`). Omit it to be notified
    /// in this session instead. `harness::spawn` is never a valid target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<BindingTarget>,
    /// Delivery-time gates, in order; each is an iii function answering
    /// `{ decision: "allow" | "skip", payload?, reason? }`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<ConditionSpec>,
    /// When the observer stops delivering; top-level `once` is the shorthand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lifecycle: Option<LifecycleRequest>,
    /// What no field above took. Refused ([`refuse_unknown`]): a dropped end is one the
    /// caller tells the user about.
    #[serde(flatten)]
    #[schemars(skip)]
    unknown: std::collections::BTreeMap<String, Value>,
}

/// A rule the user asked for. An object, so that it can say more
/// about itself later; strict, so that a field this version does not know is
/// refused instead of dropped without a word.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// What the user asked for, in their own words. Each notification brings
    /// it back, so the session still knows what to do after a compaction. At
    /// most 1000 characters.
    pub text: String,
    /// What you settled that the sentence does not say, for whoever is
    /// notified later: which address or chat is meant, the limits agreed on,
    /// where counts are kept. Comes back with the text. At most 1000 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
}

/// The caller-settable half of a binding's lifecycle. Strict on purpose: an
/// unknown key here (the retired `expires_at` above all) is a dropped
/// deadline, so it must error naming the accepted fields, never pass.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LifecycleRequest {
    /// Remove the observer after its first delivery (same as top-level `once`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub once: Option<bool>,
    /// Lifetime delivery budget; the observer is removed on its Nth delivery.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "max_fires"
    )]
    pub max_fires: Option<u64>,
    /// Relative deadline: the observer stops this many milliseconds after it
    /// was created (the only deadline form). Set it on every observer without a
    /// `target` except a timer, to how long the work should take: if nothing
    /// fires by then, the session is notified with a notice. A one-shot observer
    /// without a `target` or this expires after 10 minutes.
    // Absolute `expires_at` was retired after repeated stale-epoch guesses
    // (two verification runs: models sent months-old round numbers);
    // `deny_unknown_fields` turns it into a field-naming error instead of a
    // silently dropped deadline.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "expires_in_ms"
    )]
    pub expires_in_ms: Option<i64>,
}

fn max_fires<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    crate::timer::whole_number(d, "max_fires", "a whole number")
}

fn expires_in_ms<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    crate::timer::whole_number(d, "expires_in_ms", "a whole number of milliseconds")
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ObserveResponse {
    pub observer_id: String,
    /// The effective `once` flag applied (after the per-function default).
    pub once: bool,
    /// The time now, in UTC.
    pub now: String,
    /// When the observer ends by itself, in UTC. Absent: it has no end. If this is not the
    /// end the user asked for, unobserve it and observe again; tell them this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_at: Option<String>,
    /// Advisory only — the observer was CREATED. Says what applied by default or
    /// what looks suspicious in its wiring (e.g. a filter naming a key someone
    /// already wrote). Read it and act on it if it applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl ObserveResponse {
    fn new(observer_id: String, once: bool, expires_at: Option<i64>, note: Option<String>) -> Self {
        use crate::usage_daily::utc_label;
        Self {
            observer_id,
            once,
            now: utc_label(crate::types::message::AgentMessage::now_ms()),
            ends_at: expires_at.map(utc_label),
            note,
        }
    }
}

/// Agent-facing unobserve contract. The id is the `observer_id`
/// `harness::observe` returned.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(rename = "UnobserveArgs")]
pub struct UnobserveRequest {
    /// The `observer_id` that `harness::observe` returned; `observer_id` names it too.
    #[serde(alias = "observer_id")]
    pub id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UnobserveResponse {
    pub removed: bool,
}

/// The contract agents get for the intercepted observe functions — shown as the
/// native provider tool AND overlaid onto `engine::functions::info/list` responses, so
/// discovery describes exactly what the intercept accepts.
pub const OBSERVE_TOOL_DESC: &str = "Observe a function for the current harness session: each time it runs, omit `target` to be \
     notified in this session with what it returned, or name a non-harness `target.function_id` \
     to call with it. Pass the function's `args` when it takes them and `filters` on its \
     `input.<field>` to choose calls. Without a `target`, set `lifecycle.expires_in_ms` (except on a \
     timer) to how long the work should take; a one-shot observer without it expires after 10 \
     minutes with a notice. When the user asked for it, pass their sentence as `rule.text` and what you settled as `rule.how`; for \
     \"every time X happens, do Y\" also `once: false` and an end in `lifecycle`; then tell the user what you set up and until when. Returns `{ observer_id, once }` with `now` and `ends_at`; a `note` is advice about the observer, which was \
     created either way. Call-target results are discarded and do not return to this session.";
pub const UNOBSERVE_TOOL_DESC: &str = "Remove an observer the current harness session created (`id` is the observer_id \
     harness::observe returned).";

/// The intercept's request schema for a control id, for discovery overlays.
pub fn control_contract(function_id: &str) -> Option<(&'static str, Value)> {
    match function_id {
        OBSERVE_ID => Some((
            OBSERVE_TOOL_DESC,
            crate::surface::schema_value::<ObserveRequest>(),
        )),
        UNOBSERVE_ID => Some((
            UNOBSERVE_TOOL_DESC,
            crate::surface::schema_value::<UnobserveRequest>(),
        )),
        _ => None,
    }
}

/// What the intercept answers for a control id — `{ observer_id, once,
/// note? }` / `{ removed }`. It keeps the raw `functions::info` details
/// (console, hooks, contract ledger) honest; the model-visible copy strips
/// response schemas.
pub fn control_response_schema(function_id: &str) -> Option<Value> {
    match function_id {
        OBSERVE_ID => Some(crate::surface::schema_value::<ObserveResponse>()),
        UNOBSERVE_ID => Some(crate::surface::schema_value::<UnobserveResponse>()),
        _ => None,
    }
}

pub fn native_control_tools(policy: &CompiledPolicy) -> Vec<AgentFunction> {
    [
        (
            OBSERVE_ID,
            OBSERVE_TOOL_DESC,
            crate::surface::schema_value::<ObserveRequest>(),
        ),
        (
            UNOBSERVE_ID,
            UNOBSERVE_TOOL_DESC,
            crate::surface::schema_value::<UnobserveRequest>(),
        ),
    ]
    .into_iter()
    .filter(|(function_id, _, _)| policy.offers(function_id))
    .map(|(function_id, description, parameters)| AgentFunction {
        name: function_id.to_string(),
        description: description.to_string(),
        parameters,
        label: None,
        execution_mode: Some("sequential".to_string()),
    })
    .collect()
}

/// The registered contracts, reached only by a call that bypasses the turn
/// loop's intercept (the iii CLI, a worker, another harness's agent).
pub const OBSERVE_DIRECT_DESC: &str = "Observe a function for the harness session named in `session_id` (required outside a \
     turn: an existing session of this harness). Each time the function runs, omit `target` to \
     notify that session with what it returned (a session another harness runs gets it as a new \
     turn there), or name a non-harness `target.function_id` to call with it. Pass the \
     function's `args` when it takes them and `filters` on its `input.<field>` to choose calls. \
     Without a `target`, set `lifecycle.expires_in_ms` (except on a timer); a one-shot observer \
     without it expires after 10 minutes with a notice. When the user asked for it, pass \
     their sentence as `rule.text` and what you settled as `rule.how`; for \"every time X happens, do Y\" also `once: false` and an end \
     in `lifecycle`. The session's last turn policy, or \
     `default_functions` when it ran none, decides what may be observed and called. Returns \
     `{ observer_id, once }` with `now` and `ends_at`; a `note` is advice about the observer, which was created either way.";
pub const UNOBSERVE_DIRECT_DESC: &str = "Remove an observer the session named in `session_id` (required outside a turn) created; \
     `id` is the observer_id harness::observe returned.";

/// `harness::observe` called directly: the in-turn contract plus the session
/// it observes for, which a turn supplies itself.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DirectObserveRequest {
    /// The session to observe for, an existing session of this harness.
    /// Required: there is no calling turn to take it from.
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(flatten)]
    pub observe: ObserveRequest,
}

/// `harness::unobserve` called directly: the in-turn contract plus the
/// owning session.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DirectUnobserveRequest {
    /// The session that created the observer. Required: there is no calling
    /// turn to take it from.
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(flatten)]
    pub unobserve: UnobserveRequest,
}

/// The session a direct call names: present, and stored by this harness's
/// session manager.
async fn direct_session<'a>(
    deps: &Deps,
    function_id: &str,
    session_id: Option<&'a str>,
) -> Result<(&'a str, crate::clients::session::StoredSession), HarnessError> {
    let Some(session_id) = session_id.filter(|id| !id.is_empty()) else {
        return Err(HarnessError::InvalidRequest(format!(
            "{function_id} outside a turn needs `session_id`: pass the session it acts for"
        )));
    };
    match deps.session().await.stored(session_id).await? {
        Some(stored) => Ok((session_id, stored)),
        None => Err(HarnessError::InvalidRequest(format!(
            "session `{session_id}` does not exist"
        ))),
    }
}

/// A direct `harness::observe`: the intercept's [`handle`] for the named
/// session, under its last turn's policy. A session with no iii turn (never
/// run, or run by another harness) takes `default_functions`, the policy of
/// every other parentless direct entry point.
pub async fn direct_observe(
    deps: &Deps,
    req: DirectObserveRequest,
) -> Result<ObserveResponse, HarnessError> {
    let (session_id, stored) = direct_session(deps, OBSERVE_ID, req.session_id.as_deref()).await?;
    let cfg = deps.cfg().await;
    let record = crate::state::get_turn(&deps.iii, session_id, cfg.session_timeout_ms).await?;
    let foreign = stored
        .harness
        .as_deref()
        .is_some_and(|h| !h.is_empty() && h != super::harnesses::III);
    // Only iii's turn loop runs post-turn validators.
    if foreign && req.observe.function_id == crate::hooks::ON_POST_TURN_FN {
        return Err(HarnessError::InvalidRequest(format!(
            "session `{session_id}` runs on another harness, whose turns never run a post-turn \
             validator: `{}` cannot gate them",
            crate::hooks::ON_POST_TURN_FN
        )));
    }
    // A rule's turns ask first, and only iii's own turn loop can hold them to it.
    let source = &req.observe.function_id;
    if foreign
        && req.observe.target.is_none()
        && (req.observe.rule.is_some() || source == crate::finished::ON_SESSION_FINISHED_FN)
    {
        return Err(HarnessError::InvalidRequest(format!(
            "session `{session_id}` runs on another harness: a `rule`, and waiting for the end of \
             another session, need a session iii runs itself."
        )));
    }
    // An iii session notified by an observer runs on the last turn's model and options: with none it
    // could only fail at delivery.
    if record.is_none() && !foreign && req.observe.target.is_none() {
        return Err(HarnessError::InvalidRequest(format!(
            "session `{session_id}` has never run a turn, so an observer that notifies it has no model to run on: \
             send it a first message, or name a `target` to call instead"
        )));
    }
    let caller = match &record {
        Some(record) => CallerModel::from_options(&record.options),
        None => CallerModel {
            model: "",
            provider: None,
            functions: cfg.default_functions.as_ref(),
            function_call_id: None,
        },
    };
    let policy = CompiledPolicy::from(caller.functions);
    let made_by = MadeBy::Client;
    handle(
        deps,
        req.observe,
        session_id,
        made_by,
        Some(caller),
        &policy,
    )
    .await
}

/// A direct `harness::unobserve`: the intercept's owner-checked removal for
/// the named session.
pub async fn direct_unobserve(
    deps: &Deps,
    req: DirectUnobserveRequest,
) -> Result<UnobserveResponse, HarnessError> {
    let (session_id, _) = direct_session(deps, UNOBSERVE_ID, req.session_id.as_deref()).await?;
    unobserve(deps, &req.unobserve.id, session_id).await
}

/// The observing turn's dispatch policy, threaded from the dispatch
/// chokepoints so a call binding can freeze the observer's capability.
#[derive(Clone, Copy)]
pub struct CallerModel<'a> {
    pub model: &'a str,
    pub provider: Option<&'a str>,
    pub functions: Option<&'a crate::types::turn::FunctionPolicy>,
    /// The call being dispatched, as the transcript has it.
    pub function_call_id: Option<&'a str>,
}

impl<'a> CallerModel<'a> {
    pub fn from_options(options: &'a crate::types::turn::TurnOptions) -> Self {
        Self {
            model: &options.model,
            provider: options.provider.as_deref(),
            functions: options.functions.as_ref(),
            function_call_id: None,
        }
    }

    pub fn calling(self, function_call_id: &'a str) -> Self {
        Self {
            function_call_id: Some(function_call_id),
            ..self
        }
    }
}

/// The refusal of a function no agent calls. An event that agents observe says
/// so: read as a ban, it ends the work it is the way to.
fn never_called(function_id: &str) -> ResultData {
    let mut refused = call::denied_result(function_id);
    if is_harness_event(function_id) && !subscriptions::is_forbidden_source(function_id) {
        let message = format!(
            "{function_id} is an event, not a function to call. Observe it: {OBSERVE_ID} \
             {{ \"function_id\": \"{function_id}\", \"args\": {{ … }} }}."
        );
        refused.details["message"] = json!(message);
        refused.content = vec![ContentBlock::text(message)];
    }
    refused
}

/// The single per-call invocation chokepoint. Observe controls and a locked
/// caller's exact self-targeted `harness::send` are handled inline with
/// trusted caller context; the model cannot forge session-lock ownership.
/// Everything else invokes the target normally. Every call site (the turn loop,
/// `harness::function::call`, and the hook-held release path) routes through
/// here so trusted context cannot be bypassed — and so every result, error
/// results included, leaves through one capture-time size cap (MOT-4498).
#[allow(clippy::too_many_arguments)]
pub async fn invoke(
    deps: &Deps,
    engine: &EngineClient,
    policy: &CompiledPolicy,
    function_id: &str,
    namespace: Option<&str>,
    arguments: &Value,
    session_id: &str,
    caller_holds_session_lock: bool,
    caller: Option<CallerModel<'_>>,
) -> ResultData {
    invoke_for(
        deps,
        crate::private_form::Reader::agent(session_id),
        engine,
        policy,
        function_id,
        namespace,
        arguments,
        session_id,
        caller_holds_session_lock,
        caller,
    )
    .await
}

/// [`invoke`], for a `reader` of the conversation other than its agent: private values
/// are cut out of what it is answered, and counted, as for that one.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn invoke_for(
    deps: &Deps,
    reader: crate::private_form::Reader<'_>,
    engine: &EngineClient,
    policy: &CompiledPolicy,
    function_id: &str,
    namespace: Option<&str>,
    arguments: &Value,
    session_id: &str,
    caller_holds_session_lock: bool,
    caller: Option<CallerModel<'_>>,
) -> ResultData {
    if function_id == crate::private_form::ASK_ID {
        return crate::private_form::not_here();
    }
    if agents_never_call(function_id) {
        return never_called(function_id);
    }
    if let Some(reason) = crate::limits::persons_only(function_id, arguments) {
        return ResultData {
            content: vec![ContentBlock::text(reason)],
            is_error: true,
            details: json!({ "error": "policy_denied", "function_id": function_id }),
        };
    }
    // Every dispatch below is made for this session and says so.
    let engine = &engine.for_session(session_id);
    // A control this harness answers itself, named in another namespace, would
    // reach that namespace's harness without this one's guards (a spawn there
    // seeds a parentless child): refuse it. The ones answered past here then
    // all run in the implicit namespace. A send is among them: the foreign
    // harness check reads only this namespace's session store.
    let implicit = crate::clients::engine::resolve_namespace(function_id, None);
    if let Some(ns) = namespace.filter(|ns| *ns != implicit)
        && is_harness_control(function_id)
    {
        return error_result(format!(
            "harness controls run only in this harness's namespace ({implicit}); \
             {function_id} was called in namespace {ns}"
        ));
    }
    if function_id == crate::functions::SEND_ID
        && let Some(refusal) = agent_send_refusal(deps, arguments, session_id).await
    {
        return call::invocation_error_result(Some("agent_send_unsupported".into()), refusal);
    }
    if function_id == OBSERVE_ID {
        return intercept_observe(deps, arguments, session_id, caller, policy).await;
    }
    let files_only;
    let mut start_note = None;
    let arguments =
        match scaffold_start_approval(deps, policy, function_id, arguments, session_id).await {
            call::StartGate::Pass => arguments,
            call::StartGate::Deny(denied) => return denied,
            call::StartGate::FilesOnly(args, note) => {
                files_only = args;
                start_note = Some(note);
                &files_only
            }
        };
    let witness =
        match super::delete_session_tree::begin_dispatch(deps, session_id, function_id).await {
            Ok(id) => id,
            Err(error) => {
                return call::invocation_error_result(Some(error.code().into()), error.to_string());
            }
        };
    let send = send_invocation_context(
        function_id,
        arguments,
        session_id,
        caller_holds_session_lock,
    );
    let (mut result, outcome_unknown) = if let Some(request) = send {
        (
            intercept_send(deps, engine, request, session_id).await,
            false,
        )
    } else {
        match function_id {
            OBSERVE_ID => (
                intercept_observe(deps, arguments, session_id, caller, policy).await,
                false,
            ),
            UNOBSERVE_ID => (
                intercept_unobserve(deps, arguments, session_id).await,
                false,
            ),
            crate::functions::observers_list::OBSERVERS_LIST_ID
            | crate::functions::observers_list::OBSERVERS_DISPOSE_ID
            | crate::ask_store::WITHDRAW_ID
            | crate::tell::TELL_ID
            | crate::tell::peers::PEERS_ID
            | crate::functions::link_card::ID
            | crate::linked_items::LINK_ID
            | crate::linked_items::UNLINK_ID
            | crate::linked_items::LINKS_ID => {
                // In-turn controls always target their caller. External console
                // calls bypass this chokepoint and continue supplying session_id.
                match with_caller_session_id(function_id, arguments, session_id) {
                    Ok(args) => {
                        call::invoke_target_classified(
                            engine,
                            policy,
                            function_id,
                            namespace,
                            &args,
                        )
                        .await
                    }
                    Err(error) => (refused_arguments(function_id, &error), false),
                }
            }
            // Tag the job with its owner so `harness::stop` can reap it
            // (`shell::kill-session-jobs`), and with its call, so the person
            // finds it beside that call (`crate::background`); the stamps
            // overwrite forged ones.
            "shell::exec_bg" => {
                crate::background::watch(deps, namespace.unwrap_or(&implicit)).await;
                let call_id = caller.and_then(|caller| caller.function_call_id);
                match with_job_owner(arguments, session_id, call_id) {
                    Ok(args) => {
                        call::invoke_target_classified(
                            engine,
                            policy,
                            function_id,
                            namespace,
                            &args,
                        )
                        .await
                    }
                    Err(error) => (refused_arguments(function_id, &error), false),
                }
            }
            internal if agent_call_forbidden(internal) => (call::denied_result(internal), false),
            _ => {
                call::invoke_target_classified(engine, policy, function_id, namespace, arguments)
                    .await
            }
        }
    };
    // A timeout or broken transport does not cancel the remote invocation.
    // Keep its witness until an operator can establish completion; deletion
    // fails closed instead of treating the local error result as the call's exit.
    // The flag is classified by the harness from the structured SDK error,
    // never from the target-controlled result text.
    if !outcome_unknown
        && let Err(error) = super::delete_session_tree::end_dispatch(deps, &witness).await
    {
        return call::invocation_error_result(Some(error.code().into()), error.to_string());
    }
    if let (Some(note), false) = (start_note, result.is_error) {
        result.content.push(ContentBlock::text(note));
    }
    // Before the cap: a value cut in half would not be recognised.
    let result = Box::pin(crate::private_form::clean(deps, reader, result)).await;
    call::cap_result(result, deps.cfg().await.max_result_bytes)
}

/// Whether [`invoke`] would settle this call inside the harness — a
/// control-plane interception with its own multi-step writes (`harness::send`
/// into the running turn, an observe = durable record + observer) — rather
/// than dispatch it to the engine. Interceptions are short and NOT safe to
/// drop midway, so the stop race in the turn loop skips them: only an engine
/// dispatch, the long-running case, is interruptible. Mirrors the match in
/// [`invoke`].
pub fn is_locally_intercepted(
    function_id: &str,
    arguments: &Value,
    session_id: &str,
    caller_holds_session_lock: bool,
) -> bool {
    send_invocation_context(
        function_id,
        arguments,
        session_id,
        caller_holds_session_lock,
    )
    .is_some()
        || matches!(function_id, OBSERVE_ID | UNOBSERVE_ID)
}

/// The controls this harness answers itself, in its own namespace, instead
/// of dispatching them: the turn loop's own and every [`is_locally_intercepted`] id.
pub fn is_harness_control(function_id: &str) -> bool {
    matches!(
        function_id,
        crate::functions::SEND_ID
            | crate::functions::SPAWN_ID
            | crate::functions::ASK_ID
            | crate::agent_extend::EXTEND_ID
            | crate::todo::TODO_ID
            | crate::tell::TELL_ID
            | crate::tell::peers::PEERS_ID
            | OBSERVE_ID
            | UNOBSERVE_ID
    ) || crate::side_chat::consult::is_source(function_id)
}

/// A harness-hosted event, hook or internal trigger target (`harness::on-timer`,
/// `harness::on-session-deleted`, `harness::hook::on-pre-call`, ...). Its
/// handler trusts its input, and an agent call carries the harness worker's
/// authority, so a direct call would forge the event for every session that
/// reacts to it (a forged timer fires other sessions' observers). Agents may
/// observe these; they never call them.
fn is_harness_event(function_id: &str) -> bool {
    function_id.starts_with("harness::")
        && function_id
            .rsplit("::")
            .next()
            .is_some_and(|segment| segment.starts_with("on-"))
}

/// What no agent calls, whatever its policy says.
pub(crate) fn agents_never_call(function_id: &str) -> bool {
    agent_call_forbidden(function_id) || is_harness_event(function_id)
}

/// Agent calls carry the harness worker's authority. Private state accessors
/// do not check their caller, so neither those nor credential-management RPCs
/// may be reached by agents, even with `allow = ["*"]`. Namespace claims are
/// likewise reserved for the worker itself, and so is disposing observers by
/// id: the harness created every binding's observer, so its authority would
/// dispose any session's. Console/operator calls bypass this agent boundary;
/// ordinary provider and public state calls remain valid.
fn agent_call_forbidden(function_id: &str) -> bool {
    function_id.starts_with("harness::delete-session-tree")
        || function_id == crate::ask_store::ANSWER_ID
        || function_id == crate::ask_store::DISMISS_ID
        || function_id == crate::functions::ask_settle::SETTLE_ID
        || function_id == "kanban::question::answer"
        || function_id == crate::state::CLAIM_NAMESPACE_ID
        || function_id == crate::bindings::OBSERVERS_DISPOSE_ID
        // A forged child-report event would use up a sibling's report.
        || function_id == crate::child_report::SOURCE_ID
        || function_id == crate::functions::EDIT_QUEUED_ID
        // Console controls that name any session: removing another session's
        // queued message, or disposing a whole session tree's observers.
        || function_id == crate::functions::UNQUEUE_ID
        || function_id == crate::functions::MOVE_QUEUED_ID
        || function_id == crate::functions::TEARDOWN_ID
        // The person's choice on a failed turn, of any session too.
        || function_id == crate::accounts::RETRY_ID
        // `harness::function::call` takes the session lock a running step
        // already holds: an agent calling it for its own session deadlocks,
        // and recursive pipeline invocation is never an agent need.
        || function_id == crate::functions::FUNCTION_CALL_ID
        // Releases a held call: an agent would approve a call the person
        // has to (a sub-agent in another harness, H32), whatever the mode.
        || function_id == crate::functions::FUNCTION_RESOLVE_ID
        // What a person types in a private form, and what is made of it, is
        // theirs and the harness's. An agent only asks, in its own turn.
        || (function_id.contains("secrets::form::")
            && function_id != crate::private_form::ASK_ID
            && function_id != crate::private_form::READERS_ID)
        // The target of every binding's observer: a direct call names its
        // binding in the payload, so it could deliver into another session.
        || function_id == crate::functions::observer_deliver::DELIVER_ID
        // Another harness's turn controls, and the calls its worker makes
        // back: an agent must not drive an agent that runs with its own
        // permissions.
        || is_foreign_harness_control(function_id)
        || function_id == crate::functions::ext_turn::REPORT_ID
        // It ends the commands of the conversations it is given, in the
        // person's name.
        || function_id.ends_with(crate::functions::stop::KILL_SESSION_JOBS)
        // It calls what an MCP client from outside names, with that worker's
        // authority: no conversation is in it.
        || crate::limits::function_of("mcp-server::", function_id) == Some("handler")
        // The same of opengantry's governed port, for who is connected there.
        || crate::limits::function_of("gantry::", function_id) == Some("middleware")
        // It writes in a conversation as the person.
        || function_id == crate::side_chat::consult::talk::SAID_ID
        || function_id == crate::functions::ext_turn::ASK_OPEN_ID
        || function_id == crate::functions::agent_named::ID
        || function_id == crate::titles::regenerate::ID
        // The person's app draws and reports a widget with these, and asks what
        // is on the Dashboard, by its id alone; the last two take what the engine tells their worker.
        || matches!(
            function_id,
            "cockpit::widgets::open"
                | "cockpit::widgets::kept"
                | "cockpit::widgets::report"
                | "cockpit::widgets::on-event"
                | "cockpit::widgets::on-conversation-deleted"
        )
        // Only the worker an answer went to reports its relay; and the
        // Needs-you index is the person's, kept from the gate's events.
        || function_id == crate::ask_store::RELAY_ID
        || function_id == crate::needs_you::LIST_ID
        || function_id == crate::needs_you::approvals::ON_APPROVAL_ID
        // What the workers know of any conversation it is asked about, for the
        // person's Context.
        || function_id == crate::context_widgets::LIST_ID
        // Moving a chat to another harness is the person's call from the
        // harness selector, and so is the write behind it.
        || function_id == crate::functions::switch::SWITCH_ID
        || function_id == crate::clients::session::SET_HARNESS_FN
        || [
            "harness::state::",
            // The key that ties another harness's agent to its chat.
            "harness::chat-key::",
            // What a conversation asks the person about, and what the person
            // always allows in it.
            "harness::limits::",
            // What a chat does at its usage limit is the person's call.
            "harness::usage-limits::",
            // What is called for a conversation outside its turns, and the
            // person's yes to it.
            "harness::outside::",
            // What the widgets that agents write reach, by their own name.
            "widget::",
            // What the gate asks the person, and how. It refuses these to
            // agents too, but a call typed in a shell doesn't pass there.
            "approval::",
            "provider::openai-codex::login::",
            "provider::openai-codex::auth::",
            "provider-openai-codex::state::",
            "mcp-client::",
            // `acp-client::agents::probe` starts processes.
            "acp-client::",
            // The target of the shells' notices: whoever calls it, or has an
            // observer call it, puts a command in anyone's conversation.
            "harness::background::",
            // provider-claude-code's Chat harness: the observer that ends a
            // conversation's background session, the list of its terminals.
            "claude-code::",
            // It runs Anthropic's installer on the person's computer.
            "provider::claude-code::install",
            // The hand-off text is for the worker that opens an agent session.
            crate::handoff::HANDOFF_PREFIX,
            // An import with `continue_in`, and an attach, make the ADE call `<ns>::harness::adopt` one hop later.
            "ade::conversations::",
            // A call that is charged by the minute, and the person's yes to it.
            "voice::talk::",
        ]
        .iter()
        .any(|prefix| function_id.starts_with(prefix))
        || is_private_state(function_id)
}

/// Any worker's private state accessors, by the form of their names: one that
/// claims its state later is not in a list. code-runner has the same.
pub(crate) fn is_private_state(function_id: &str) -> bool {
    ["::state::get", "::state::list", "::state::compare-and-set"]
        .iter()
        .any(|suffix| function_id.ends_with(suffix))
}

/// `<ns>::harness::turn|cancel|answer|steer|release|adopt|sessions`: what
/// this harness or the import (`adopt`) calls in the worker that runs a
/// foreign conversation (`steer` types a message into its running turn), and
/// what the ADE's import dialog calls in another harness's worker
/// (`sessions`, which lists that agent's own sessions). This harness's own
/// `harness::turn` has no namespace before it, so it never matches. Also
/// `<ns>::background::list|read|stop|on-changed` (H26): the person's tray
/// reads and stops another harness's background shells and monitors; an
/// agent must not. And `<ns>::harness::options::get|set|reset|on-changed`:
/// the person picks a chat's agent options; an agent must not.
fn is_foreign_harness_control(function_id: &str) -> bool {
    use crate::functions::harnesses::{
        ADOPT_SUFFIX, ANSWER_SUFFIX, BACKGROUND_SUFFIXES, CANCEL_SUFFIX, OPTIONS_SUFFIXES,
        RELEASE_SUFFIX, SESSIONS_SUFFIX, STEER_SUFFIX, TURN_SUFFIX,
    };
    [
        TURN_SUFFIX,
        CANCEL_SUFFIX,
        ANSWER_SUFFIX,
        STEER_SUFFIX,
        RELEASE_SUFFIX,
        ADOPT_SUFFIX,
        SESSIONS_SUFFIX,
    ]
    .iter()
    .chain(BACKGROUND_SUFFIXES.iter())
    .chain(OPTIONS_SUFFIXES.iter())
    .any(|suffix| function_id.ends_with(suffix))
}

/// An agent's send to a conversation another harness runs, refused: that
/// harness's agent works with its own permissions (H18). The refusal points at
/// the one way in, a sub-agent there (`harness::spawn { harness }`, H32).
/// `requested` is the send's `harness`, `stored` the target session's stored
/// one.
pub(crate) fn agent_send_refusal_for(
    requested: Option<&str>,
    stored: Option<&str>,
) -> Option<String> {
    let foreign = |h: &&str| !h.is_empty() && *h != crate::functions::harnesses::III;
    requested
        .filter(foreign)
        .or(stored.filter(foreign))
        .map(|h| {
            format!(
                "An agent cannot send to a conversation that runs in another harness ({h}). \
                 To give an agent there a task, call harness::spawn with \"harness\":\"{h}\" \
                 (and the session_id of a child you started there to give it another)."
            )
        })
}

/// [`agent_send_refusal_for`] for an agent's `harness::send` made in
/// `caller`'s turn. The caller's own session runs in iii, so a send to it
/// needs no read; a failed read refuses.
async fn agent_send_refusal(deps: &Deps, arguments: &Value, caller: &str) -> Option<String> {
    let requested = arguments.get("harness").and_then(Value::as_str);
    if let Some(refusal) = agent_send_refusal_for(requested, None) {
        return Some(refusal);
    }
    let target = arguments
        .get("session_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && *id != caller)?;
    match deps.session().await.stored(target).await {
        Ok(stored) => agent_send_refusal_for(None, stored.as_ref()?.harness.as_deref()),
        Err(error) => Some(format!(
            "An agent's send to {target} was refused: the harness it runs in could not be \
             read ({error})."
        )),
    }
}

/// Why only the agent's own turn calls `target`, whatever its policy says: not
/// a delivery, nor a queue. The harness answers `harness::*` there itself, by
/// the limits of the conversation that calls. `workflow::start` trusts the
/// `caller_fs_root` its pre-call hook stamps from the caller's turn, and
/// `workflow-result::submit` the caller session it stamps: a call that skips
/// that hook could pick the folder every node of a run works in, or deliver
/// another node's result.
pub(crate) fn own_turn_only(target: &str) -> Option<String> {
    if target.starts_with("harness::") {
        return Some(format!(
            "`{target}` goes by the conversation that calls it: call it from a turn"
        ));
    }
    matches!(target, "workflow::start" | "workflow-result::submit").then(|| {
        format!(
            "a `{target}` that no turn makes skips the pre-call hook that stamps the caller: call \
             it from a turn"
        )
    })
}

fn send_invocation_context(
    function_id: &str,
    arguments: &Value,
    session_id: &str,
    caller_holds_session_lock: bool,
) -> Option<crate::functions::send::SendRequest> {
    if function_id != crate::functions::SEND_ID || !caller_holds_session_lock {
        return None;
    }
    let request: crate::functions::send::SendRequest =
        serde_json::from_value(arguments.clone()).ok()?;
    (request.session_id.as_deref() == Some(session_id)).then_some(request)
}

async fn intercept_send(
    deps: &Deps,
    engine: &EngineClient,
    request: crate::functions::send::SendRequest,
    caller_session_id: &str,
) -> ResultData {
    let to = request.session_id.as_deref();
    let sender = crate::calling_chat::of_call(deps, engine, caller_session_id, to).await;
    match boxed(|| {
        crate::functions::send::handle_from_invoke(deps, request, caller_session_id, true, sender)
    })
    .await
    {
        Ok(response) => match serde_json::to_value(response) {
            Ok(value) => call::normalized_result(value),
            Err(error) => call::invocation_error_result(
                None,
                format!("{}: {error}", crate::functions::SEND_ID),
            ),
        },
        Err(error) => call::invocation_error_result(
            Some(error.code().to_string()),
            format!("{}: {error}", crate::functions::SEND_ID),
        ),
    }
}

/// Stamp `session_id` with the calling session. Refuses what is no object: the
/// target would read an array field by field, `session_id` first.
fn with_caller_session_id(
    function_id: &str,
    arguments: &Value,
    session_id: &str,
) -> Result<Value, HarnessError> {
    let Some(mut args) = arguments.as_object().cloned() else {
        return Err(HarnessError::InvalidRequest(
            "the arguments must be a JSON object".into(),
        ));
    };
    args.insert("session_id".into(), json!(session_id));
    let args = Value::Object(args);
    Ok(if function_id == crate::linked_items::LINK_ID {
        crate::linked_items::as_the_agents(args)
    } else {
        args
    })
}

/// [`with_caller_session_id`], and the call that starts the job.
pub(super) fn with_job_owner(
    arguments: &Value,
    session_id: &str,
    call_id: Option<&str>,
) -> Result<Value, HarnessError> {
    let mut args = with_caller_session_id("shell::exec_bg", arguments, session_id)?;
    if let Some(map) = args.as_object_mut() {
        match call_id {
            Some(id) => map.insert("function_call_id".into(), Value::String(id.to_string())),
            None => map.remove("function_call_id"),
        };
    }
    Ok(args)
}

fn refused_arguments(function_id: &str, error: &HarnessError) -> ResultData {
    call::invocation_error_result(Some(error.code().into()), format!("{function_id}: {error}"))
}

/// The `once` default, by SHAPE — the single semantic that killed three of
/// five discovery runs when it was one rule for everything:
///
/// * explicit always wins;
/// * `harness::on-timer` is once by definition (a deadline that repeats is a
///   cron);
/// * `cron::on-tick` is recurring by definition;
/// * an observer that NOTIFIES (no target function) is once: it parks its
///   session, and a park that silently observes again forever is the worse
///   surprise;
/// * a CALL binding is STANDING: "handle every arrival" is what agents mean
///   when they bind work to an event stream — runs 1 and 5 both created
///   intended-standing handlers, got the old once default, and silently lost
///   every event after the first.
///
/// The standing default is not silent either: `standing_binding_advisory`
/// tells the observer it is standing and to bound or remove it.
fn effective_once(req: &ObserveRequest) -> bool {
    if let Some(once) = req
        .once
        .or_else(|| req.lifecycle.as_ref().and_then(|l| l.once))
    {
        return once;
    }
    match req.function_id.as_str() {
        crate::timer::ON_TIMER_FN => true,
        CRON_ON_TICK_FN => false,
        _ => is_notify_shape(req),
    }
}

/// Whether the observer notifies — no explicit target function, so each
/// delivery is a notification into the observing session.
fn is_notify_shape(req: &ObserveRequest) -> bool {
    req.target.is_none()
}

/// Validate a `harness::on-timer` observe and resolve `{ in_ms }` to an
/// absolute `{ at }` BEFORE the observer is created — observer args replay
/// unchanged to the timer's added hook on every reconnect, and a relative
/// countdown replayed after a restart would silently restart from zero.
/// Strict here, lenient in the provider: agents get told about a nonsense
/// deadline when they observe; a replayed past-due `at` still fires.
fn resolve_timer_request(req: &mut ObserveRequest) -> Result<(), HarnessError> {
    if req.function_id != crate::timer::ON_TIMER_FN {
        return Ok(());
    }
    if !effective_once(req) {
        return Err(HarnessError::InvalidRequest(
            "a timer fires exactly once — for recurrence observe `cron::on-tick` (with a \
             lifecycle bound)"
                .into(),
        ));
    }
    let args: crate::timer::TimerRequestArgs = serde_json::from_value(req.args.clone())
        .map_err(|e| HarnessError::InvalidRequest(format!("harness::on-timer args: {e}")))?;
    let now = crate::types::message::AgentMessage::now_ms();
    let at = crate::timer::resolve_fire_at(&args, now).map_err(HarnessError::InvalidRequest)?;
    if at <= now {
        return Err(HarnessError::InvalidRequest(format!(
            "timer `at` ({at}) is in the past — pass epoch MILLISECONDS, or use `in_ms` for a \
             relative deadline"
        )));
    }
    if at - now > crate::timer::MAX_TIMER_MS {
        return Err(HarnessError::InvalidRequest(format!(
            "timer deadline is more than 7 days out ({at}) — a deadline that far away is \
             usually an epoch mix-up; use `in_ms` for a relative deadline"
        )));
    }
    req.args = json!({ "at": at });
    Ok(())
}

/// The `$eq` value of a top-level filter on `path` (`input.scope`).
fn filter_eq<'a>(filters: &'a Value, path: &str) -> Option<&'a Value> {
    filters.get(path)?.get("$eq")
}

/// Advisory for a standing call binding (no `once`): agents keep creating
/// one-run kickoffs without `once: true`, leaving observers that re-run their
/// call on every future matching event. Purely informative — deliberate
/// standing watchers ignore it.
///
/// Cron gets its own version: recurring is its point, but a recurring cron
/// with NO lifecycle bound fires forever, and every live run that created
/// one meant it as a deadline or a bounded sweep (rctest7's 69 fires; both
/// discovery runs left one firing past their own teardown claim).
///
/// An observer that notifies is one-shot by default, so a standing one was asked for with
/// `once: false`: it has no call to re-run, and the cost is a new paid turn
/// in the observing session per event (MOT-5449).
fn standing_binding_advisory(req: &ObserveRequest, once: bool) -> Option<String> {
    if once {
        return None;
    }
    let bounded = req
        .lifecycle
        .as_ref()
        .is_some_and(|l| l.max_fires.is_some() || l.expires_in_ms.is_some());
    if is_notify_shape(req) && req.function_id != CRON_ON_TICK_FN {
        if bounded {
            return None;
        }
        return Some(
            "note: this observer NOTIFIES and is STANDING (`once: false`) — every future matching \
             event notifies this session with a new paid turn until unobserved. It has NO END: \
             don't tell the user that it stops by itself. Bound it with \
             lifecycle { max_fires | expires_in_ms } or unobserve it in your teardown so it \
             cannot notify you forever."
                .to_string(),
        );
    }
    if req.function_id == CRON_ON_TICK_FN {
        if bounded {
            return None;
        }
        let expr = req
            .args
            .get("expression")
            .and_then(Value::as_str)
            .unwrap_or("?");
        return Some(format!(
            "warning: this cron is UNBOUNDED — `{expr}` fires at every boundary FOREVER until \
             unobserved, and each tick delivers its own paid reaction (a notified turn or a \
             dispatched call). This observer was still CREATED. A deadline wants \
             `harness::on-timer` with args {{ \"in_ms\": <ms> }} (fires once, exactly on time) — \
             or keep this cron and pass `once: true`; a bounded run sets lifecycle \
             {{ max_fires | expires_in_ms }}; a deliberate forever-cron must be unobserved by \
             your teardown."
        ));
    }
    Some(
        "note: this call binding is STANDING — it re-runs its call on EVERY future matching \
         event until unobserved. That is the default for a call target (per-event work is \
         what a call binding means); pass `once: true` for a one-shot, and give a standing \
         binding a lifecycle bound ({ max_fires | expires_in_ms }) or unobserve it in your \
         teardown so it cannot fire forever."
            .to_string(),
    )
}

/// The `(scope, key)` a keyed `state::on-changed` observer watches through
/// its `$eq` filters — the only shape whose pre-existing value can be checked
/// cheaply when the observer is created.
fn watched_state_key(req: &ObserveRequest) -> Option<(&str, &str)> {
    if req.function_id != STATE_ON_CHANGED_FN {
        return None;
    }
    Some((
        filter_eq(&req.filters, "input.scope").and_then(Value::as_str)?,
        filter_eq(&req.filters, "input.key").and_then(Value::as_str)?,
    ))
}

fn prewritten_key_note(scope: &str, key: &str) -> String {
    format!(
        "warning: state {scope}/{key} ALREADY holds a value — state changes do not replay, so \
         writes from before this observer never reach it, and a condition counting arrivals \
         (state::barrier) starts without them. If earlier writers matter, observe BEFORE \
         starting them, or reconcile the gate against what is already written."
    )
}

/// Advisory for a state observer on a key somebody already wrote. Discovery
/// run 2: the finish gate — a barrier over three suppliers — was created
/// mid-setup, AFTER the first supplier's done event had happened; it starved
/// at 2/3 forever and only the deadline path saved the run. The stale value
/// is detectable when the observer is created, so say so. Fail-open: a lookup
/// error produces no note.
async fn prewritten_key_advisory(deps: &Deps, req: &ObserveRequest) -> Option<String> {
    let (scope, key) = watched_state_key(req)?;
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let existing = crate::state::state_get(&deps.iii, scope, key, timeout_ms)
        .await
        .ok()?;
    if existing.is_null() {
        return None;
    }
    Some(prewritten_key_note(scope, key))
}

/// Advisory for a `state::on-changed` observer with no `input.key` filter:
/// it fires for EVERY key written in the scope (or every write anywhere, with
/// no scope either) — order signals, done markers, completion keys, all of
/// it. Created beside a keyed observer it double-fires every event, and every
/// delivery is its own unthrottled paid reaction (rctest-k7m3 postmortem).
/// Purely informative — a deliberate catch-all watcher ignores it.
fn state_catchall_advisory(req: &ObserveRequest, once: bool) -> Option<String> {
    if req.function_id != STATE_ON_CHANGED_FN || filter_eq(&req.filters, "input.key").is_some() {
        return None;
    }
    let scope = filter_eq(&req.filters, "input.scope").and_then(Value::as_str);
    let gated = if req.conditions.is_empty() {
        ""
    } else {
        " that passes its conditions"
    };
    match (scope, once) {
        // The fan-in wave (MOT-5408): a one-shot gated by a barrier that
        // names its arrivals notifies once, on the writes it names, so no stray
        // key wins and nothing fans out.
        (Some(_), true) if names_its_arrivals(req) => None,
        // Any other one-shot is removed on the FIRST write that reaches it,
        // so the risk is the wrong write winning (a count barrier counts any
        // key).
        (Some(scope), true) => Some(format!(
            "note: this one-shot state observer has no `input.key` filter, so the FIRST write of \
             ANY key in scope \"{scope}\"{gated} (a progress or done marker included) fires it and \
             removes it. If only specific writes should fire it, add an `input.key` filter, or \
             list their keys in a state::barrier `expect` array."
        )),
        // No scope: every state write anywhere (the harness's own records
        // included) reaches it, conditions or not.
        (None, true) => Some(format!(
            "warning: this one-shot state observer filters on neither `input.scope` nor \
             `input.key`, so the first state write in ANY scope{gated}, other runs' traffic \
             included, fires it. Filter it to this run's scope at minimum."
        )),
        // Scope-only is CORRECT for the per-event-unique-key shape (producers
        // writing `item-1`, `item-2`, … so nothing overwrites) — discovery
        // run 7 created exactly that, read the old "add a `key`" push as an
        // instruction, pinned `key: "shipment"`, and its producers' unique
        // keys then matched nothing at all. State the trade-off; do not pick
        // a side.
        (Some(scope), false) => Some(format!(
            "note: this state observer has no `input.key` filter, so it fires for EVERY key \
             written in scope \"{scope}\" — done markers and progress keys included — and every \
             matching write{gated} dispatches its own unthrottled paid reaction. That is the \
             RIGHT shape when producers write one unique key per event (item-1, item-2, …); keep \
             this scope private to those events. Add an `input.key` filter ONLY if every producer \
             writes that exact key."
        )),
        (None, false) => Some(format!(
            "warning: this state observer filters on neither `input.scope` nor `input.key` — it \
             fires for EVERY state write in EVERY scope, including other runs' traffic, and each \
             one{gated} dispatches its own unthrottled paid reaction. Filter it to this run's \
             scope at minimum."
        )),
    }
}

/// Whether a condition picks the writes that reach the binding: a
/// `state::barrier` whose `expect` is a list accepts only those arrivals,
/// while a count accepts any key.
fn names_its_arrivals(req: &ObserveRequest) -> bool {
    req.conditions.iter().any(|condition| {
        condition.function_id == "state::barrier"
            && condition
                .config
                .as_ref()
                .and_then(|config| config.get("expect"))
                .is_some_and(Value::is_array)
    })
}

async fn intercept_observe(
    deps: &Deps,
    args: &Value,
    session_id: &str,
    caller: Option<CallerModel<'_>>,
    policy: &CompiledPolicy,
) -> ResultData {
    let req: ObserveRequest = match serde_json::from_value(args.clone()) {
        Ok(r) => r,
        Err(e) => return error_result(format!("invalid {OBSERVE_ID} arguments: {e}")),
    };

    match handle(deps, req, session_id, MadeBy::Agent, caller, policy).await {
        Ok(resp) => ok_result(&resp),
        Err(e) => error_result(e.to_string()),
    }
}

async fn intercept_unobserve(deps: &Deps, args: &Value, session_id: &str) -> ResultData {
    let req: UnobserveRequest = match serde_json::from_value(args.clone()) {
        Ok(req) => req,
        Err(error) => {
            return error_result(format!("{UNOBSERVE_ID} requires a string `id`: {error}"));
        }
    };
    match unobserve(deps, &req.id, session_id).await {
        Ok(resp) => ok_result(&resp),
        Err(e) => error_result(e.to_string()),
    }
}

async fn unobserve(
    deps: &Deps,
    id: &str,
    session_id: &str,
) -> Result<UnobserveResponse, HarnessError> {
    // An agent-created post-turn validator? Owner-checked in the registry.
    if let Some(removed) = deps.hooks.dispose_owned(id, session_id).await {
        return Ok(UnobserveResponse { removed });
    }

    let store = deps.bindings().await;
    let binding = store
        .get(id)
        .await
        .map_err(|e| HarnessError::State(format!("binding lookup failed: {e}")))?;

    if let Some(binding) = binding {
        // Owner-only: there is no reaction lineage — a session removes its
        // own observers, the console uses `harness::observers::dispose`, and
        // nothing else may.
        if binding.owner.session_id != session_id {
            return Err(HarnessError::InvalidRequest(
                "observer belongs to a different session".to_string(),
            ));
        }
        if binding.observer_id.is_some() {
            crate::bindings::dispose_observer(deps, &binding.id).await;
        }
        store
            .delete(id)
            .await
            .map_err(|e| HarnessError::State(format!("binding delete failed: {e}")))?;
        return Ok(UnobserveResponse { removed: true });
    }

    // No record: already removed (a `once` that fired, or someone else's
    // teardown). `removed: false` is the honest answer, not an error.
    Ok(UnobserveResponse { removed: false })
}

/// What the turns an observer made now wakes are held to: what the session's
/// last turn was, running or over, whoever makes the observer. A session that
/// another harness runs by now has no such turn: its old one here says nothing.
async fn mark_of(
    deps: &Deps,
    session_id: &str,
    turn: Option<&TurnRecord>,
) -> Result<Option<AtMost>, HarnessError> {
    let Some(at_most) = turn.and_then(|turn| turn.at_most) else {
        return Ok(None);
    };
    let stored = deps.session().await.stored(session_id).await?;
    let harness = stored.and_then(|stored| stored.harness);
    let elsewhere = harness.is_some_and(|h| !h.is_empty() && h != super::harnesses::III);
    Ok((!elsewhere).then_some(at_most))
}

/// Other names for an observer's end that callers have used.
const ENDS: [&str; 6] = [
    "deadline",
    "ends_at",
    "expires_at",
    "expires_in",
    "expires_in_ms",
    "until",
];

/// Refuse a field nobody reads, and say where it belongs. The engine adds its own with a
/// `_`, and `description` only names the call. An agent's own `session_id` says nothing:
/// its turn does.
fn refuse_unknown(unknown: &std::collections::BTreeMap<String, Value>) -> Result<(), HarnessError> {
    let mut names = unknown.keys().map(String::as_str);
    let Some(name) =
        names.find(|name| !name.starts_with('_') && !["description", "session_id"].contains(name))
    else {
        return Ok(());
    };
    let belongs = if ENDS.contains(&name) {
        "The observer's end belongs in `lifecycle`, as milliseconds from now: `\"lifecycle\": { \
         \"expires_in_ms\": 3600000 }`."
    } else if name == "max_fires" {
        "It belongs in `lifecycle`: `\"lifecycle\": { \"max_fires\": 3 }`."
    } else {
        "It takes function_id, namespace, args, filters, label, action, rule, collect, once, \
         target, conditions and lifecycle."
    };
    Err(HarnessError::InvalidRequest(format!(
        "{OBSERVE_ID} has no field `{name}`, so nothing is observed. {belongs}"
    )))
}

/// Build the durable binding an observe describes, create ONE observer aimed
/// at the delivery hop, and hand the id back. Both shapes — notify, mechanical
/// call — produce the same record; only the target differs.
async fn handle(
    deps: &Deps,
    mut req: ObserveRequest,
    session_id: &str,
    made_by: MadeBy,
    caller: Option<CallerModel<'_>>,
    policy: &CompiledPolicy,
) -> Result<ObserveResponse, HarnessError> {
    refuse_unknown(&req.unknown)?;
    validate_object("args", &req.args)?;
    validate_object("filters", &req.filters)?;
    // The one harness hook point an agent MAY observe: a post-turn validator
    // for ITS OWN session. The session scope is force-stamped, so an agent
    // can gate its own completions but never anyone else's.
    if req.function_id == crate::hooks::ON_POST_TURN_FN {
        let functions = caller.and_then(|caller| caller.functions);
        // Boxed: every observe would hold this path in its future, and a debug
        // build's default thread stack has no room for both.
        return Box::pin(observe_post_turn(deps, req, session_id, policy, functions)).await;
    }
    reject_forbidden_source(&req.function_id)?;
    reject_own_end(&req, session_id)?;
    reject_filters_on_words(&req)?;
    if let Some(other) = finished_session(&req) {
        reject_end_elsewhere(explicit_namespace(&req))?;
        reject_in_a_turn_that_asks(deps, session_id).await?;
        // Before the look whether it exists: that is for those who may read it.
        may_read(deps, session_id, policy, other)
            .await
            .map_err(|why| {
                HarnessError::InvalidRequest(format!(
                    "waiting for another session's end needs the right to read it: {why}. The user \
                     can allow `{}` for this session, or the other session can send this one a \
                     message with `harness::send` when it is done.",
                    crate::functions::STATUS_ID
                ))
            })?;
    }
    reject_unknown_session(deps, &req).await?;
    may_observe(policy, explicit_namespace(&req), &req.function_id)?;

    validate_lifecycle(req.lifecycle.as_ref())?;
    validate_event_action(req.action.as_deref())?;
    validate_rule(req.rule.as_ref())?;
    let once = effective_once(&req);
    validate_collect(&req, once)?;
    validate_count(&req, once)?;
    // Idempotency is based on the caller's RELATIVE request (timer `in_ms`,
    // lifecycle `expires_in_ms`). Resolving first would mint a different
    // absolute deadline on every retry and defeat the dedup.
    let dedup = registration_dedup_key(&req, once);
    resolve_timer_request(&mut req)?;
    let now_ms = crate::types::message::AgentMessage::now_ms();
    let requested_deadline = resolved_expires_at(req.lifecycle.as_ref(), now_ms);
    let default_deadline = requested_deadline
        .is_none()
        .then(|| default_observer_deadline(&req, once, now_ms))
        .flatten();
    let expires_at = requested_deadline.or(default_deadline);

    reject_settled_compose_operation(deps, &req).await?;
    let cfg = deps.cfg().await;
    // Leafness is lineage, not a policy shape: a root under a narrow
    // allow-list cannot spawn either, and must keep both binding shapes.
    let turn = crate::state::get_turn(&deps.iii, session_id, cfg.session_timeout_ms).await?;
    let has_parent = turn
        .as_ref()
        .is_some_and(|r| r.parent.is_some() || r.display_parent_session_id.is_some());
    reject_leaf_control_plane(
        policy,
        has_parent,
        req.target.as_ref().map(|t| t.function_id.as_str()),
    )?;
    let expires_at = leaf_observer_deadline(
        policy,
        has_parent,
        expires_at,
        now_ms,
        cfg.default_pending_timeout_ms,
    );
    let target = resolve_target(deps, &req, session_id, policy).await?;
    authorize_conditions(deps, &req.conditions, session_id, policy).await?;
    let host = resolve_source_namespace(deps, &req).await;
    if finished_session(&req).is_some() {
        reject_end_elsewhere(host.namespace.as_deref())?;
    }
    let at_most = mark_of(deps, session_id, turn.as_ref()).await?;
    // An unqualified source can resolve outside its implicit namespace
    // (`default`, Compose's): the policy must allow it where it is observed.
    authorize_source(policy, host.namespace.as_deref(), &req.function_id)?;
    if subscriptions::hears_others_calls(&req.function_id) {
        // Boxed: its future is deep, and it is polled inside a turn.
        Box::pin(approval_allows(
            deps,
            &req.function_id,
            host.namespace.as_deref(),
            session_id,
            &json!({}),
            policy.asks(),
            SOURCE_ADVICE,
        ))
        .await
        .map_err(HarnessError::InvalidRequest)?;
    }

    let topology = deps.topology.lock().await;
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    // Idempotency: an identical re-observe (a model retry, a re-run prompt in
    // the same session) returns the standing binding instead of wiring a twin
    // that double-delivers forever.
    let store = deps.bindings().await;
    if let Some(existing) = store.find_duplicate(session_id, &dedup).await? {
        let standing = store.get(&existing).await?;
        let stopped = standing.as_ref().is_some_and(Binding::is_stopped);
        let ends_at = standing.and_then(|binding| binding.lifecycle.expires_at);
        let note = stopped.then(|| STOPPED_NOTE.to_string());
        return Ok(ObserveResponse::new(existing, once, ends_at, note));
    }
    if let Some(other) = finished_session(&req) {
        crate::finished::reject_circle(&store.list().await?, session_id, other)?;
    }
    let mut binding = Binding {
        id: format!("sub_{}", uuid::Uuid::new_v4().simple()),
        observer_id: None,
        source: Some(source_at(&req, host.namespace.clone())),
        owner: OwnerScope {
            session_id: session_id.to_string(),
            root_session_id: None,
        },
        target,
        conditions: req.conditions.clone(),
        lifecycle: Lifecycle {
            once,
            max_fires: req.lifecycle.as_ref().and_then(|l| l.max_fires),
            expires_at,
        },
        // The observer's policy, frozen: a delivered call is checked against
        // what the session could call WHEN IT OBSERVED, never against a
        // policy that widened afterwards.
        capability: caller.and_then(|c| c.functions.cloned()),
        dedup_key: Some(dedup),
        fires: 0,
        claimed_at: None,
        brake: None,
        progress: None,
        made_by: Some(made_by),
        at_most,
        created_at: crate::types::message::AgentMessage::now_ms(),
    };
    // Durable BEFORE the observer exists: a delivery that arrives before the
    // attach below must still resolve its record. The reservation and
    // per-owner capacity check are one CAS-backed operation; a deadline that
    // lapsed since resolution surfaces as `ReserveOutcome::Exhausted`.
    require_reserved(store.reserve(&binding).await?)?;
    // The deadline is a timer from the moment the record is durable; every
    // later delete of the record (rollback below included) cancels it.
    crate::bindings::expiry::schedule_deadline(deps, &binding);

    let Some(handle) = crate::bindings::observe_binding(deps, &binding) else {
        let _ = store.delete(&binding.id).await;
        return Err(HarnessError::Internal(format!(
            "binding {} has no source to observe",
            binding.id
        )));
    };
    match store.attach_observer_id(&binding, &binding.id).await {
        Ok(crate::bindings::AttachOutcome::Attached(current)) => {
            binding = *current;
        }
        Ok(crate::bindings::AttachOutcome::Gone) => {
            // A fast one-shot was delivered and removed before the attach
            // landed. Its observer still needs explicit disposal.
            crate::bindings::dispose_observer(deps, &binding.id).await;
        }
        Err(error) => {
            // The caller must never see a failed observe while its observer
            // stays live.
            crate::bindings::dispose_observer(deps, &binding.id).await;
            let _ = store.delete(&binding.id).await;
            return Err(error);
        }
    }

    // A preflight snapshot cannot close the Compose operation's asynchronous
    // activation window. Recover a missed terminal event now; the harness's
    // own terminal Compose watch and every engine worker change retry it from
    // the record.
    crate::bindings::compose::schedule(deps, &binding);
    drop(topology);

    let pending = match readiness(&handle).await {
        Readiness::Active => false,
        Readiness::Pending => true,
        Readiness::Failed(reason) => {
            // Refused by the engine or by the function's worker: nothing can
            // ever deliver, so the observe fails and leaves nothing behind.
            crate::bindings::dispose_observer(deps, &binding.id).await;
            let _ = store.delete(&binding.id).await;
            return Err(HarnessError::InvalidRequest(format!(
                "observing `{}` failed: {reason}{}",
                req.function_id,
                no_args_hint(&reason)
            )));
        }
    };

    // An observer of its own on the work: this turn's children report only failures.
    // shortcut: a child ending during the readiness wait still reports success, accepted as one extra report.
    if crate::bindings::is_active_observer(&binding, 0)
        && crate::child_report::is_own_observer(&binding)
        && let Some(turn) = &turn
    {
        crate::child_report::report_failures_only(deps, session_id, turn.created_at).await;
    }

    let notes: Vec<String> = [
        pending
            .then(|| host.parked_note(&req.function_id))
            .flatten(),
        prewritten_key_advisory(deps, &req).await,
        standing_binding_advisory(&req, once),
        state_catchall_advisory(&req, once),
        default_deadline.and(expires_at).map(|at| {
            default_deadline_advisory(&req, at.saturating_sub(now_ms), policy.offers(UNOBSERVE_ID))
        }),
    ]
    .into_iter()
    .flatten()
    .collect();

    let note = compose_note(notes, policy.offers(UNOBSERVE_ID));
    Ok(ObserveResponse::new(binding.id, once, expires_at, note))
}

/// How an observer came out of the bounded wait.
enum Readiness {
    /// Or it was: a one-shot that fired at once is over already.
    Active,
    /// Still waiting for its function's worker (or its target).
    Pending,
    /// Ended in `error`, or `disposed` before it fired: the reason's code and
    /// message.
    Failed(String),
}

/// The engine's reason carries no closing period, so the hint brings its own.
fn no_args_hint(reason: &str) -> &'static str {
    if reason.starts_with("INVALID_ARGS") && reason.contains("takes no args") {
        ". Drop `args` and choose calls with `filters` on its `input.<field>` instead, e.g. \
         {\"input.scope\": {\"$eq\": \"<scope>\"}, \"input.key\": {\"$eq\": \"<key>\"}}."
    } else {
        ""
    }
}

async fn readiness(handle: &ObserverHandle) -> Readiness {
    match tokio::time::timeout(OBSERVE_READY_WAIT, handle.ready()).await {
        Ok(Ok(())) => Readiness::Active,
        // `ready()` also fails for one that is over because it did its work.
        Ok(Err(_)) if handle.state() == ObserverState::Disposed && handle.fires() > 0 => {
            Readiness::Active
        }
        Ok(Err(error)) => Readiness::Failed(
            handle
                .reason()
                .map(|reason| format!("{}: {}", reason.code, reason.message))
                .unwrap_or_else(|| error.to_string()),
        ),
        Err(_) => Readiness::Pending,
    }
}

/// A non-object `args` or `filters` (above all a stringified
/// `"{\"scope\":…}"` that reconciliation was off for) is refused by the
/// engine only after this call answered: the observer would never deliver.
fn validate_object(field: &str, value: &Value) -> Result<(), HarnessError> {
    if value.is_object() || value.is_null() {
        return Ok(());
    }
    Err(HarnessError::InvalidRequest(format!(
        "`{field}` must be a JSON object such as {{\"input.scope\": {{\"$eq\": \"run\"}}}}, not a \
         JSON-encoded string or any other type"
    )))
}

fn validate_lifecycle(lifecycle: Option<&LifecycleRequest>) -> Result<(), HarnessError> {
    let Some(lifecycle) = lifecycle else {
        return Ok(());
    };
    if lifecycle.max_fires == Some(0) {
        return Err(HarnessError::InvalidRequest(
            "`lifecycle.max_fires` must be at least 1".into(),
        ));
    }
    if let Some(in_ms) = lifecycle.expires_in_ms.filter(|&ms| ms <= 0) {
        return Err(HarnessError::InvalidRequest(format!(
            "`lifecycle.expires_in_ms` must be positive, got {in_ms}"
        )));
    }
    Ok(())
}

fn require_reserved(outcome: ReserveOutcome) -> Result<(), HarnessError> {
    match outcome {
        ReserveOutcome::Reserved => Ok(()),
        ReserveOutcome::Capacity => Err(HarnessError::InvalidRequest(format!(
            "observer cap reached ({} active for this session); unobserve first",
            crate::bindings::MAX_BINDINGS_PER_SESSION
        ))),
        ReserveOutcome::Exhausted => Err(HarnessError::InvalidRequest(
            "observer lifecycle expired before it could be reserved".into(),
        )),
    }
}

/// Join the advisories under one header that says the outcome FIRST.
/// Discovery run 3: a model read a warning as a redo order, removed the
/// binding, re-rolled the same request twice, then tore down its whole watch
/// set — the notes never said the observer had been created, so starting
/// over looked mandatory.
fn compose_note(notes: Vec<String>, can_unobserve: bool) -> Option<String> {
    if notes.is_empty() {
        return None;
    }
    let or_unobserve = if can_unobserve {
        " (or unobserve it)"
    } else {
        ""
    };
    Some(format!(
        "observer CREATED; everything below is advisory, not an error. Apply a named fix to THIS \
         observer{or_unobserve} rather than starting over. {}",
        notes.join(" ")
    ))
}

/// Turn events (and every other harness function but the timer; the post-turn
/// validator is handled before this guard) are not agent-observable in ANY
/// shape: a child's end reaches its parent through the harness-owned
/// `harness::child-report` observer, never through an observer on its turns. Runs before target
/// resolution, so notify, call, and would-be spawn shapes all hit it.
fn reject_forbidden_source(function_id: &str) -> Result<(), HarnessError> {
    if subscriptions::is_forbidden_source(function_id) {
        return Err(HarnessError::InvalidRequest(format!(
            "cannot observe harness function `{function_id}`: turn events are not \
             agent-observable. Observe what the work WRITES instead: the state keys or \
             database rows the tasks update (omit `target` to be notified). A spawned child's end \
             already notifies you, except a success when its spawn result said only a failed end \
             notifies you, or at all when it said no report will come; to wait on \
             what a child writes, observe this BEFORE \
             `harness::spawn`: `harness::observe {{ \"function_id\": \
             \"state::on-changed\", \"filters\": {{ \"input.scope\": {{ \"$eq\": \"<scope>\" }}, \
             \"input.key\": {{ \"$eq\": \"<key the child writes>\" }} }} }}`. To be notified when \
             another session finished (not a child you spawn, whose report notifies you), observe \
             `harness::on-session-finished` with `\"args\": {{ \"session_id\": \"<session>\" }}`: it \
             comes once nothing goes on there by itself, or at once when it had finished before. Of \
             harness functions, an agent observes only \
             `{}`, `{}`, and `{}` with a validator `target` scoped to its own session or to \
             the children it names under the `<session_id>-` prefix.",
            crate::timer::ON_TIMER_FN,
            crate::finished::ON_SESSION_FINISHED_FN,
            crate::hooks::ON_POST_TURN_FN,
        )));
    }
    Ok(())
}

/// The session whose end `req` observes.
fn finished_session(req: &ObserveRequest) -> Option<&str> {
    if req.function_id != crate::finished::ON_SESSION_FINISHED_FN {
        return None;
    }
    req.args.get("session_id").and_then(Value::as_str)
}

/// A session is named by its id here: another harness's event tells of its own.
fn reject_end_elsewhere(namespace: Option<&str>) -> Result<(), HarnessError> {
    let event = crate::finished::ON_SESSION_FINISHED_FN;
    let here = crate::clients::engine::resolve_namespace(event, None);
    match namespace {
        Some(namespace) if namespace != here => Err(HarnessError::InvalidRequest(format!(
            "`{event}` is observed in this harness's namespace (`{here}`) only, not in \
             `{namespace}`"
        ))),
        _ => Ok(()),
    }
}

/// Reading another session asks the person there, and an observer asks nobody.
async fn reject_in_a_turn_that_asks(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout_ms).await?;
    if mark_of(deps, session_id, turn.as_ref()).await?.is_none() {
        return Ok(());
    }
    Err(HarnessError::InvalidRequest(
        "a turn that asks before each call cannot wait for another session's end. Have the user \
         ask for it in a message of their own, or let the other session send this one a message \
         with `harness::send` when it is done."
            .into(),
    ))
}

/// A mistyped id would look like a session somebody deleted.
async fn reject_unknown_session(deps: &Deps, req: &ObserveRequest) -> Result<(), HarnessError> {
    let Some(named) = finished_session(req) else {
        return Ok(());
    };
    if deps.session().await.exists(named).await? {
        return Ok(());
    }
    Err(HarnessError::InvalidRequest(format!(
        "there is no session `{named}`: `session::search` finds one by its title."
    )))
}

/// A session that waits for its own end never ends.
fn reject_own_end(req: &ObserveRequest, session_id: &str) -> Result<(), HarnessError> {
    if finished_session(req) == Some(session_id) {
        return Err(HarnessError::InvalidRequest(
            "that is this session: it cannot wait for its own end. Name another one in \
             `args.session_id` (`session::search` finds it by its title)."
                .into(),
        ));
    }
    Ok(())
}

/// What a filter on another session's end may look at: what
/// [`crate::finished::readable`] always tells.
const END_FILTERS: [&str; 4] = [
    "input.outcome",
    "input.already",
    "input.finished_at",
    "input.session_id",
];

/// Filters on another session's end look at [`END_FILTERS`]; a condition looks
/// at the words.
fn reject_filters_on_words(req: &ObserveRequest) -> Result<(), HarnessError> {
    if req.function_id != crate::finished::ON_SESSION_FINISHED_FN {
        return Ok(());
    }
    let Some(other) = filter_beside(&req.filters, &END_FILTERS) else {
        return Ok(());
    };
    Err(HarnessError::InvalidRequest(format!(
        "`filters` on `{}` can look at `{}` only, not at `{other}`: use `conditions` to look at \
         what the session answered.",
        req.function_id,
        END_FILTERS.join("`, `")
    )))
}

/// The first thing `filters` looks at that is none of `paths`, spelled exactly
/// so. A part that is no filter counts as one: the engine refuses it anyway.
fn filter_beside(filters: &Value, paths: &[&str]) -> Option<String> {
    let clauses = match filters {
        Value::Null => return None,
        Value::Object(clauses) => clauses,
        other => return Some(other.to_string()),
    };
    clauses.iter().find_map(|(key, value)| match key.as_str() {
        "$and" | "$or" => match value.as_array() {
            Some(items) => items.iter().find_map(|item| filter_beside(item, paths)),
            None => Some(key.clone()),
        },
        "$not" => filter_beside(value, paths),
        path => (!paths.contains(&path)).then(|| path.to_string()),
    })
}

/// The operation a Compose progress observer filters on, `input.operation_id`.
fn compose_operation_id(req: &ObserveRequest) -> Option<&str> {
    if req.function_id != COMPOSE_PROGRESS_FN {
        return None;
    }
    filter_eq(&req.filters, "input.operation_id").and_then(Value::as_str)
}

/// Refuse an observer that notifies when the operation is already settled at preflight: its result
/// is available now, so direct the caller to read it instead of parking.
/// Completion after this read is recovered from Compose's persisted terminal
/// event after the observe and by the binding sweep. An unknown status or an
/// unavailable diagnostic still permits the observe.
async fn reject_settled_compose_operation(
    deps: &Deps,
    req: &ObserveRequest,
) -> Result<(), HarnessError> {
    let Some(operation_id) = compose_operation_id(req) else {
        return Ok(());
    };
    let Ok(snapshot) = deps
        .engine()
        .await
        .dispatch(
            "compose::operation",
            None,
            json!({ "operation_id": operation_id }),
        )
        .await
    else {
        return Ok(());
    };
    let status = snapshot
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !is_settled_operation(status) {
        return Ok(());
    }
    // Ids are daemon-global, so a settled op may be another session's that
    // reused the same fixed name (MOT-5334): say both readings.
    Err(HarnessError::InvalidRequest(format!(
        "operation `{operation_id}` already reached `{status}`. If you started it, read the \
         result with `compose::operation` now instead of observing it, and observe it BEFORE \
         starting the operation next time, in the same message. If you have NOT started it yet, \
         the id belongs to an earlier operation: pick a fresh id that starts with your session \
         id and observe again."
    )))
}

/// A compose operation reaches one of these exactly once, and never leaves it —
/// so an observer created afterwards has nothing left to wait for. Anything else
/// (`running`, or a status this harness does not know) is still in flight and
/// observes normally: an unknown status must not silently swallow an observer.
fn is_settled_operation(status: &str) -> bool {
    matches!(status, "succeeded" | "failed" | "cancelled")
}

/// A leaf may observe for its own session, but may not install a mechanical call it
/// cannot remove. The deadline half lives in [`leaf_observer_deadline`]: a leaf's observer is
/// stamped rather than refused, because a leaf with no way to wait is the
/// problem this set out to fix.
fn reject_leaf_control_plane(
    policy: &CompiledPolicy,
    has_parent: bool,
    explicit_target: Option<&str>,
) -> Result<(), HarnessError> {
    if !crate::policy::is_leaf(policy, has_parent) {
        return Ok(());
    }
    if let Some(target) = explicit_target {
        return Err(HarnessError::InvalidRequest(format!(
            "a sub-agent cannot bind a mechanical call to `{target}`: that installs durable \
             machinery it does not own and cannot remove. Omit `target` to be notified in \
             your own session instead — the event comes back to you as a message and you make the \
             call yourself."
        )));
    }
    Ok(())
}

/// Give a leaf's observer a deadline when it asked for none.
///
/// `once: true` is NOT one. It caps how many times a binding may fire, not how
/// long it waits, so a `once` observer that never fires is exactly as eternal as an
/// open-ended one — and a leaf cannot remove it. A child that created two `once`
/// Compose observers and ended its turn hung forever, and because an incomplete
/// child keeps `tree_complete` false it hung the whole run with it: 15 idle
/// minutes and a RESOURCE LIMIT on a run whose work was done (MOT-4766).
///
/// A root keeps its own deadline, or the one [`default_observer_deadline`] gave it —
/// it can unobserve, and whoever drives it has its own timeout. The leaf's cap is
/// the harness's existing patience
/// for pending work, so its observer can never outlive that.
fn leaf_observer_deadline(
    policy: &CompiledPolicy,
    has_parent: bool,
    requested: Option<i64>,
    now_ms: i64,
    pending_timeout_ms: u64,
) -> Option<i64> {
    if !crate::policy::is_leaf(policy, has_parent) {
        return requested;
    }
    let cap = now_ms.saturating_add(pending_timeout_ms as i64);
    Some(requested.map_or(cap, |asked| asked.min(cap)))
}

/// Resolve and VALIDATE the target an observe asks for. Two shapes (omitted
/// `target` = notify, anything else = mechanical call); past this point they
/// are one record. A binding never starts an agent — `harness::spawn` falls
/// into the call arm and is refused there with the direct-spawn migration in
/// the error.
async fn resolve_target(
    deps: &Deps,
    req: &ObserveRequest,
    session_id: &str,
    policy: &CompiledPolicy,
) -> Result<BindingTarget, HarnessError> {
    match req.target.as_ref() {
        // Notify: each event is injected into the owner session as a message.
        None => {
            let mut target = BindingTarget::new(crate::functions::SEND_ID);
            target.payload = Some(json!({
                "session_id": session_id,
                "label": req.label,
            }));
            Ok(target)
        }
        // A mechanical call. Gated twice: the observer's own policy, and the
        // deployment's approval gate — a delivered call runs outside any turn
        // and can never raise a prompt.
        Some(requested) => {
            validate_call_target(&requested.function_id, policy)
                .map_err(HarnessError::InvalidRequest)?;
            validate_event_into(requested.event_into.as_deref())?;
            let target = requested.clone();
            let arguments = target.payload.clone().unwrap_or_else(|| json!({}));
            if let Some(reason) = crate::limits::persons_only(&target.function_id, &arguments) {
                return Err(HarnessError::InvalidRequest(reason));
            }
            crate::limits::inner_calls(
                deps,
                session_id,
                Some(policy),
                &target.function_id,
                None,
                &arguments,
            )
            .await
            .map_err(HarnessError::InvalidRequest)?;
            // Said now, not by an observer that is there and never calls.
            crate::limits::runs_unattended(policy, &target.function_id, &arguments)
                .map_err(|reason| told(&reason, OBSERVER_ADVICE))?;
            let limited = policy.asks();
            approval_allows_unattended(deps, &target.function_id, session_id, &arguments, limited)
                .await
                .map_err(HarnessError::InvalidRequest)?;
            // A delivered scaffold can start (its payload is projected only
            // then), running a compose::add no approval hook sees.
            let whatever = Value::Null;
            if let Some(adds) = crate::limits::also_calls(&target.function_id, &whatever, None) {
                approval_allows_unattended(deps, adds, session_id, &json!({}), limited)
                    .await
                    .map_err(HarnessError::InvalidRequest)?;
            }
            Ok(target)
        }
    }
}

/// Conditions execute with worker authority too, so they cross the same
/// observe boundary as the delivery target.
async fn authorize_conditions(
    deps: &Deps,
    conditions: &[ConditionSpec],
    session_id: &str,
    policy: &CompiledPolicy,
) -> Result<(), HarnessError> {
    for condition in conditions {
        validate_call_target(&condition.function_id, policy)
            .map_err(HarnessError::InvalidRequest)?;
        check_condition_config(condition.config.as_ref())?;
        let arguments = json!({
            "event": null,
            "condition_config": condition.config.clone().unwrap_or(Value::Null),
            "binding": { "id": null, "fires": 0 },
            "context": { "owner_session_id": session_id },
        });
        let id = &condition.function_id;
        approval_allows_unattended(deps, id, session_id, &arguments, policy.asks())
            .await
            .map_err(HarnessError::InvalidRequest)?;
    }
    Ok(())
}

/// Validate the one host-interpreted presentation field. The action is plain
/// display text; it never participates in routing or authorization.
fn validate_event_action(action: Option<&str>) -> Result<(), HarnessError> {
    match action {
        Some(action) if action.trim().is_empty() => Err(HarnessError::InvalidRequest(
            "`action` must be a non-empty string describing the event".into(),
        )),
        _ => Ok(()),
    }
}

/// The answer when the same rule is set up again after its brake stopped it.
const STOPPED_NOTE: &str = "This observer is there already, and it is stopped: nothing but itself \
     set it off. When the user wants it to go on, remove it with `harness::unobserve` and observe \
     again.";

/// The longest `rule.text` and `rule.how`, in characters: they come back with every notification.
const RULE_MAX: usize = 1_000;

/// `collect` where nothing is ever collected is a mistake the agent can mend.
fn validate_collect(req: &ObserveRequest, once: bool) -> Result<(), HarnessError> {
    let why = match req.function_id.as_str() {
        _ if !req.collect => return Ok(()),
        crate::timer::ON_TIMER_FN | CRON_ON_TICK_FN => "a clock is delivered as often as it ticks",
        _ if !is_notify_shape(req) => "a call `target` gets every event by itself",
        _ if once => "it delivers once: give `once: false` as well",
        _ => return Ok(()),
    };
    Err(HarnessError::InvalidRequest(format!(
        "`collect` has no effect on this observer: {why}"
    )))
}

/// More than one event and only the first one cannot both be meant. A timer has one.
fn validate_count(req: &ObserveRequest, once: bool) -> Result<(), HarnessError> {
    let count = req.lifecycle.as_ref().and_then(|l| l.max_fires);
    match count.filter(|count| *count > 1) {
        Some(count) if once && req.function_id != crate::timer::ON_TIMER_FN => {
            Err(HarnessError::InvalidRequest(format!(
                "This observer ends at its first event (`once`), so `max_fires: {count}` never \
                 counts, and nothing is observed. Give `once: false` for up to {count} events, \
                 or leave `max_fires` out."
            )))
        }
        _ => Ok(()),
    }
}

/// A rule is refused rather than cut: half a request can ask for something else.
fn validate_rule(rule: Option<&Rule>) -> Result<(), HarnessError> {
    let Some(rule) = rule else {
        return Ok(());
    };
    let fields = [
        ("rule.text", Some(&rule.text)),
        ("rule.how", rule.how.as_ref()),
    ];
    for (name, value) in fields {
        let Some(value) = value else { continue };
        if value.trim().is_empty() {
            return Err(HarnessError::InvalidRequest(format!(
                "`{name}` must not be empty"
            )));
        }
        let length = value.chars().count();
        if length > RULE_MAX {
            return Err(HarnessError::InvalidRequest(format!(
                "`{name}` has {length} characters, at most {RULE_MAX} are kept: pass only what is \
                 needed each time"
            )));
        }
    }
    Ok(())
}

/// `config` is handed to the condition AS its `condition_config`, so a config
/// whose only key is `condition_config` reaches the function nested one level
/// too deep and fails every fire. Extra keys mean the flat fields are there too.
fn check_condition_config(config: Option<&Value>) -> Result<(), HarnessError> {
    match config.and_then(Value::as_object) {
        Some(map) if map.len() == 1 && map.contains_key("condition_config") => {
            Err(HarnessError::InvalidRequest(
                "conditions[].config is the condition's condition_config itself; pass its \
                 fields (e.g. id, expect) directly, not wrapped in condition_config"
                    .into(),
            ))
        }
        _ => Ok(()),
    }
}

fn validate_event_into(pointer: Option<&str>) -> Result<(), HarnessError> {
    if pointer.is_some_and(|p| !p.is_empty() && !p.starts_with('/')) {
        return Err(HarnessError::InvalidRequest(format!(
            "`event_into` must be a JSON pointer starting with `/`, got `{}`",
            pointer.unwrap_or_default()
        )));
    }
    Ok(())
}

/// The deadline a one-shot observer that notifies gets when it asked for none.
/// `once` bounds deliveries, not time: without this, an observer on an event that never comes
/// (the command it watches died, the writer was never told the key) parks its
/// session forever. A timer or cron tick fires by itself, possibly later than
/// this default, so neither gets one.
fn default_observer_deadline(req: &ObserveRequest, once: bool, now_ms: i64) -> Option<i64> {
    let fires_by_itself = matches!(
        req.function_id.as_str(),
        crate::timer::ON_TIMER_FN
            | CRON_ON_TICK_FN
            // It comes for certain, a deleted session included.
            | crate::finished::ON_SESSION_FINISHED_FN
    );
    (once && is_notify_shape(req) && !fires_by_itself)
        .then(|| now_ms.saturating_add(DEFAULT_OBSERVER_EXPIRY_MS))
}

/// Tell the agent its observer got the default deadline, and how to choose its own.
/// A state-key observer also hears the observed way to miss it. rctest postmortem:
/// an orchestrator observed `report_ready` while its finalizer's task never
/// mentioned the key, and a finisher wrote a DATABASE table named like the state
/// scope: same word, disjoint worlds, the observer never fired.
fn default_deadline_advisory(
    req: &ObserveRequest,
    expires_in_ms: i64,
    can_unobserve: bool,
) -> String {
    // A leaf's cap can make this shorter than the default.
    let minutes = (expires_in_ms / 60_000).max(1);
    let fan_in = if req.conditions.is_empty() {
        ""
    } else {
        " The deadline must outlast the whole fan-in: a condition such as state::barrier never \
         sees a write made while nothing is observing."
    };
    // Observing again without removing this one would leave two active observers, and
    // removing it first would miss whatever happens before the new one exists.
    let extend = if can_unobserve {
        " If the work should take longer, observe again with `expires_in_ms` set to how long it \
         should take, then unobserve this observer."
    } else {
        ""
    };
    let expiry = format!(
        "note: no `lifecycle.expires_in_ms` was set, so this one-shot observer expires in {minutes} \
         minutes and notifies this session with a notice if nothing fired.{extend}{fan_in}"
    );
    if req.function_id != STATE_ON_CHANGED_FN {
        return expiry;
    }
    let scope = filter_eq(&req.filters, "input.scope")
        .and_then(Value::as_str)
        .unwrap_or("*");
    let key = filter_eq(&req.filters, "input.key")
        .and_then(Value::as_str)
        .unwrap_or("*");
    // With a condition (a `state::barrier`), only a write that passes it
    // notifies the session.
    let gated = if req.conditions.is_empty() {
        ""
    } else {
        " that passes its conditions"
    };
    format!(
        "{expiry} Only a state write (state::set, state::update, a swapping \
         state::compare-and-set or state::delete) on {scope}/{key}{gated} fires it — a database \
         table or row with the same name does NOT. Double-check that a task you spawned \
         (worker/finalizer) EXPLICITLY sets that exact scope/key when its condition is met."
    )
}

/// Resolve the RELATIVE lifecycle deadline (`expires_in_ms`) into the
/// absolute instant the binding stores. Computed AFTER the idempotency key is
/// built — like the timer's `in_ms`, resolving first would mint a different
/// absolute deadline on every model retry. `validate_lifecycle` already
/// rejected non-positive values, so the result is a future instant by
/// construction; a deadline that lapses between here and the reservation is
/// the store's `ReserveOutcome::Exhausted`.
fn resolved_expires_at(lifecycle: Option<&LifecycleRequest>, now_ms: i64) -> Option<i64> {
    lifecycle
        .and_then(|l| l.expires_in_ms)
        .map(|in_ms| now_ms.saturating_add(in_ms))
}

/// The canonicalized observe request used for same-session idempotency.
/// Built from the agent's RAW arguments (before the owner stamp) with `once`
/// normalized to its effective value; `serde_json::Value` equality is
/// key-order-insensitive, so semantically identical requests always match.
fn registration_dedup_key(req: &ObserveRequest, once: bool) -> Value {
    // A timer's deadline is compared as parsed: `600000.0` and `600000` are one request.
    let mut args = req.args.clone();
    if req.function_id == crate::timer::ON_TIMER_FN
        && let Ok(timer) = serde_json::from_value::<crate::timer::TimerRequestArgs>(args.clone())
        && let Some(fields) = args.as_object_mut()
    {
        for (key, ms) in [("at", timer.at), ("in_ms", timer.in_ms)] {
            if let Some(ms) = ms {
                fields.insert(key.into(), ms.into());
            }
        }
    }
    let mut key = json!({
        "function_id": req.function_id,
        "namespace": req.namespace,
        "args": args,
        "filters": req.filters,
        "label": req.label,
        "action": req.action,
        "lifecycle": {
            "once": once,
            "max_fires": req.lifecycle.as_ref().and_then(|l| l.max_fires),
            "expires_in_ms": req.lifecycle.as_ref().and_then(|l| l.expires_in_ms),
        },
        "target": req.target,
        "conditions": req.conditions,
    });
    // Only when given: a key stored before rules existed has no such field,
    // and the same request must still match it.
    if let Some(rule) = &req.rule {
        key["rule"] = json!(rule);
    }
    if req.collect {
        key["collect"] = json!(true);
    }
    key
}

/// Observe `harness::hook::on-post-turn` with a validator on behalf of the
/// calling agent. The validator target rides the caller's authority (same
/// rule as call bindings: only functions you could call yourself), and the
/// args' `sessions` scope is FORCE-STAMPED to the calling session —
/// self-gating only. The harness hosts the hook function; the handle is kept
/// for owner-checked removal. What the harness would refuse to call at every
/// turn's end is refused here, while the agent can still do something else.
async fn observe_post_turn(
    deps: &Deps,
    req: ObserveRequest,
    session_id: &str,
    policy: &CompiledPolicy,
    functions: Option<&crate::types::turn::FunctionPolicy>,
) -> Result<ObserveResponse, HarnessError> {
    if req.rule.is_some() || req.collect {
        return Err(HarnessError::InvalidRequest(format!(
            "`rule` and `collect` have no place on {}: a validator notifies nobody",
            crate::hooks::ON_POST_TURN_FN
        )));
    }
    let Some(validator) = req.target.as_ref().map(|t| t.function_id.clone()) else {
        return Err(HarnessError::InvalidRequest(format!(
            "{} needs `target.function_id` — the validator function (e.g. fp::pipe); an observer \
             that notifies is meaningless for a hook",
            crate::hooks::ON_POST_TURN_FN
        )));
    };
    validate_call_target(&validator, policy).map_err(HarnessError::InvalidRequest)?;
    let raw = if req.args.is_null() {
        json!({})
    } else {
        req.args.clone()
    };
    let mut args: crate::hooks::HookArgs = serde_json::from_value(raw)
        .map_err(|e| HarnessError::InvalidRequest(format!("invalid post-turn hook args: {e}")))?;
    args.sessions = Some(
        validate_post_turn_scope(session_id, args.sessions.take())
            .map_err(HarnessError::InvalidRequest)?,
    );
    let template = args.payload.clone().unwrap_or_else(|| json!({}));
    if let Some(reason) = crate::limits::persons_only_without_folder(&validator, &template) {
        return Err(HarnessError::InvalidRequest(reason));
    }
    crate::limits::inner_calls(deps, session_id, Some(policy), &validator, None, &template)
        .await
        .map_err(HarnessError::InvalidRequest)?;
    crate::limits::still_runs(functions, &validator, &template)
        .map_err(|reason| told(&reason, VALIDATOR_ADVICE))?;
    let limited = policy.asks();
    approval_allows(
        deps,
        &validator,
        None,
        session_id,
        &template,
        limited,
        VALIDATOR_ADVICE,
    )
    .await
    .map_err(HarnessError::InvalidRequest)?;
    let args = serde_json::to_value(&args)
        .map_err(|e| HarnessError::InvalidRequest(format!("hook args serialize: {e}")))?;
    let topology = deps.topology.lock().await;
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    let handle = observe_validator(
        &deps.hooks,
        Source::function(crate::hooks::ON_POST_TURN_FN).args(args),
        validator,
        crate::ids::agents_validator_id(),
        session_id.to_string(),
    );
    let observer_id = deps.hooks.record_owned(session_id, handle.clone());
    drop(topology);
    if let Readiness::Failed(reason) = readiness(&handle).await {
        deps.hooks.dispose_owned(&observer_id, session_id).await;
        return Err(HarnessError::InvalidRequest(format!(
            "post-turn validator observer failed: {reason}"
        )));
    }
    let note = format!(
        "post-turn validator bound to THIS session only ({session_id}); unobserve it with \
         this id when the goal is met."
    );
    Ok(ObserveResponse::new(observer_id, false, None, Some(note)))
}

/// A post-turn validator's observer. The engine puts its metadata on each call of
/// the validator: the call says which session it is for, as every other one does.
/// When the engine disposes it while the harness is away, it is observed again
/// under the same id, the one its agent holds, as long as the agent still owns it.
pub(crate) fn observe_validator(
    hooks: &crate::hooks::HookRegistry,
    source: Source,
    validator: String,
    id: String,
    session_id: String,
) -> ObserverHandle {
    let options = ObserverOptions::default()
        .id(id.clone())
        .metadata(crate::clients::engine::check_stamp(&session_id));
    let handle = hooks
        .iii
        .observe_with(source.clone(), validator.as_str(), options);
    let hooks = hooks.clone();
    crate::observers::when_disposed_while_away(&handle, move || {
        hooks.replace_owned(&id, || {
            let handle = observe_validator(&hooks, source, validator, id.clone(), session_id);
            // No agent waits on this observe, so a refusal is only this log line.
            let replaced = handle.clone();
            tokio::spawn(async move {
                match readiness(&replaced).await {
                    Readiness::Failed(reason) if replaced.state() == ObserverState::Error => {
                        tracing::warn!(observer = %replaced.id(), %reason, "post-turn validator not observed again: the engine refused it");
                    }
                    _ => {}
                }
            });
            handle
        });
    });
    handle
}

/// The sessions an agent-created post-turn validator may gate: itself, or
/// children it names under the `<own-session>-` prefix (the `harness::spawn`
/// `session_id` convention). No patterns → just itself. Anything else is out
/// of scope — an agent must never gate sessions it does not own.
fn validate_post_turn_scope(
    session_id: &str,
    requested: Option<Vec<String>>,
) -> Result<Vec<String>, String> {
    let Some(patterns) = requested.filter(|p| !p.is_empty()) else {
        return Ok(vec![session_id.to_string()]);
    };
    let child_prefix = format!("{session_id}-");
    for pattern in &patterns {
        if pattern != session_id && !pattern.starts_with(&child_prefix) {
            // A foreign id carrying the spawn `-child-` convention is a prompt
            // written for ANOTHER session (a copied example, an e2e-authored
            // prompt run in a console chat): still refused, but name the exact
            // substitution so the retry is mechanical, not inferential.
            let suggestion = pattern
                .split_once("-child-")
                .map(|(_, tail)| {
                    format!(
                        ". This pattern names another session's child — for a child of THIS \
                         session use `{child_prefix}child-{tail}` (and spawn it under that id)"
                    )
                })
                .unwrap_or_default();
            return Err(format!(
                "post-turn hook sessions pattern `{pattern}` is out of scope: an agent may \
                 gate itself (`{session_id}`) or children it spawns under its own prefix \
                 (`{child_prefix}*`) only{suggestion}"
            ));
        }
    }
    Ok(patterns)
}

/// Gate a call binding's target. `harness::*` is refused outright — a binding
/// can notify its owner or call a plain function, never start an agent or
/// re-enter the harness control plane (the observe controls included) — and
/// everything else must be callable by the OBSERVER: the delivered call runs
/// with worker authority outside the turn loop, so without this a narrowed
/// session could wire a reaction to any function on the bus.
fn validate_call_target(target: &str, policy: &CompiledPolicy) -> Result<(), String> {
    if target.is_empty() {
        return Err("`function_id` must name the function to call".into());
    }
    if let Some(reason) = own_turn_only(target) {
        return Err(format!(
            "`{target}` is not a binding target: {reason}. A binding can notify you (omit \
             `target`) or call a plain non-harness function; it never starts an agent. Spawn \
             children directly from a turn and observe what they write."
        ));
    }
    if agent_call_forbidden(target) {
        return Err(format!(
            "`{target}` is not available to agents, including through bindings"
        ));
    }
    if let Some(reason) = crate::limits::persons_only(target, &Value::Null) {
        return Err(reason);
    }
    if !policy.allows(target) {
        return Err(format!(
            "`{target}` is not permitted by this session's dispatch policy — a reaction can \
             only call functions you can call yourself"
        ));
    }
    // A reaction's payload is fixed or projected only at delivery time, where
    // `start: true` would run compose::add with the ide's authority; so the
    // target needs compose::add whatever the payload says now.
    let adds = crate::limits::also_calls(target, &Value::Null, None);
    if let Some(adds) = adds.filter(|adds| !policy.allows(adds)) {
        return Err(format!(
            "`{target}` as a reaction needs {adds} as well: its `start: true` runs \
             {adds}, and a delivered payload can set it. Call it from a turn instead"
        ));
    }
    let namespace = crate::clients::engine::resolve_namespace(target, None);
    if adds.is_some() && crate::limits::in_another_stack(target, &namespace) {
        let reason = crate::limits::starts_elsewhere(target);
        return Err(format!("{reason}. Call it from a turn instead"));
    }
    Ok(())
}

/// The dispatch policy is only HALF the gate: it says what this turn may call,
/// not whether the deployment wants a human to approve each call. A call an
/// observer delivers runs with worker authority outside any turn, so it never
/// reaches `approval::gate` and can never prompt — binding a `needs_approval`
/// target would silently convert "a human approves each call" into "it runs
/// unattended, forever".
///
/// So ask the approval-gate what it WOULD decide (`approval::evaluate` is
/// side-effect-free — probing must not write a pending record nobody asked
/// for) and bind only what it allows outright.
///
/// Fail-open ONLY when the project has no gate: a direct call needs no approval
/// there either, so the reaction grants nothing the session did not already
/// have. Any other failure fails CLOSED, a gate that is away
/// ([`crate::hooks::HookRegistry::gate_settled`]) included — an undetermined
/// verdict must not become a standing unattended call.
///
/// `limited`: the session has limits of its own, by which the caller judged
/// the call. The gate then leaves the asking to them where the person said so.
pub(crate) async fn approval_allows_unattended(
    deps: &Deps,
    target: &str,
    session_id: &str,
    arguments: &Value,
    limited: bool,
) -> Result<(), String> {
    approval_allows(
        deps,
        target,
        None,
        session_id,
        arguments,
        limited,
        OBSERVER_ADVICE,
    )
    .await
}

/// Why what the agent asks for is not made, and what it can do instead.
fn told(reason: &str, advice: &str) -> HarnessError {
    let why = reason.trim_end_matches('.');
    HarnessError::InvalidRequest(format!("{why}. {advice}"))
}

/// What the agent reads when the gate withholds what an observer would call.
pub(crate) const OBSERVER_ADVICE: &str = "A call an observer delivers runs outside any turn and \
     cannot ask for approval, so it cannot be bound. Call it yourself on a turn its notification \
     starts, or have an operator allow it.";

/// The same, of a post-turn validator.
pub(crate) const VALIDATOR_ADVICE: &str = "The harness calls a validator at the end of each turn, \
     where nobody can be asked, so it must be a function that is allowed without asking. Use \
     another validator, check the result yourself before you end the turn, or have an operator \
     allow it.";

/// The same, of the function an observer listens to. When the agent observes, no call
/// is there yet: the gate is asked with no arguments, which says whether the function
/// runs without asking at all. Whether the agent may hear a call that comes is asked
/// then, with that call's arguments (`may_hear` in `observer_deliver.rs`).
pub(crate) const SOURCE_ADVICE: &str = "An observer hears the calls others make of a function, the \
     console's for the person too, so it has to be one that runs without asking. Observe an event \
     of its worker (`<worker>::on-<event>`), call the function yourself on a turn, or have an \
     operator allow it.";

/// [`approval_allows_unattended`] in `namespace` (the implicit one when none),
/// telling the agent `advice` when the gate withholds the call.
pub(crate) async fn approval_allows(
    deps: &Deps,
    target: &str,
    namespace: Option<&str>,
    session_id: &str,
    arguments: &Value,
    limited: bool,
    advice: &str,
) -> Result<(), String> {
    let arguments = Some(arguments);
    match approval_verdict(deps, target, namespace, session_id, arguments, limited).await {
        Ok(Verdict::Allow) => Ok(()),
        Ok(Verdict::Withheld { verdict, reason }) => Err(format!(
            "`{target}` is `{verdict}` for this session: {reason}. {advice}"
        )),
        Err(problem) => {
            tracing::warn!(target, error = %problem, "approval probe failed; refusing the call");
            Err(format!(
                "could not check whether `{target}` needs approval ({problem}); refused while that \
                 is not known"
            ))
        }
    }
}

/// Whether `session_id` may read the session `other` with nobody asked, as
/// `harness::status` would show it: by `policy`, by what the session may call
/// now, and by the approval gate.
pub(crate) async fn may_read(
    deps: &Deps,
    session_id: &str,
    policy: &CompiledPolicy,
    other: &str,
) -> Result<(), String> {
    let read = crate::functions::STATUS_ID;
    let now = crate::limits::check::functions_now(deps, session_id)
        .await
        .map_err(|e| e.to_string())?;
    let now = now.map(|now| CompiledPolicy::from(now.as_ref()));
    if !policy.allows(read) || now.as_ref().is_some_and(|now| !now.allows(read)) {
        return Err(format!(
            "`{read}` is not permitted by this session's dispatch policy"
        ));
    }
    let limited = policy.asks() || now.is_some_and(|now| now.asks());
    let arguments = json!({ "session_id": other, "verbose": true });
    match approval_verdict(deps, read, None, session_id, Some(&arguments), limited).await? {
        Verdict::Allow => Ok(()),
        Verdict::Withheld { verdict, reason } => {
            Err(format!("`{read}` is `{verdict}` for it: {reason}"))
        }
    }
}

/// Why the approval gate refuses `target` to `session_id`'s agent, or can't say
/// whether it does; `None` when it would let it run or ask the person.
pub(crate) async fn approval_denies(
    deps: &Deps,
    target: &str,
    namespace: &str,
    session_id: &str,
    arguments: &Value,
    limited: bool,
) -> Option<String> {
    let (namespace, arguments) = (Some(namespace), Some(arguments));
    match approval_verdict(deps, target, namespace, session_id, arguments, limited).await {
        Ok(Verdict::Withheld { verdict, reason }) if verdict == "deny" => Some(reason),
        Ok(_) => None,
        Err(problem) => {
            tracing::warn!(target, error = %problem, "approval probe failed; refusing the call");
            Some(format!(
                "could not check whether {target} is denied ({problem})"
            ))
        }
    }
}

/// What the approval gate would decide, without a pending record.
pub(crate) enum Verdict {
    /// `allow`, or the project has no approval gate.
    Allow,
    Withheld {
        verdict: String,
        reason: String,
    },
}

/// Ask `approval::evaluate` (side-effect-free). Open ONLY when the project has
/// no gate; an undetermined verdict is an `Err`, which callers fail closed, and
/// so is one about a call whose `arguments` are not known (`None`).
pub(crate) async fn approval_verdict(
    deps: &Deps,
    target: &str,
    namespace: Option<&str>,
    session_id: &str,
    arguments: Option<&Value>,
    limited: bool,
) -> Result<Verdict, String> {
    let gated = boxed(|| deps.hooks.gate_settled(None)).await?;
    // No approval gate in this project: the same verdict as its absence below,
    // without an engine error per observe.
    if !gated && deps.function_known_absent(APPROVAL_EVALUATE_ID).await {
        return Ok(Verdict::Allow);
    }
    const UNKNOWN: &str = "its arguments are not known by name, and a rule can turn on them";
    if arguments.is_none() && gated {
        return Err(UNKNOWN.into());
    }
    // Where the functions are not listed yet, only this call says whether a gate is
    // there. Asked with no arguments, its verdict says nothing of a call not known.
    let nothing = json!({});
    let asked = arguments.unwrap_or(&nothing);
    let resp = deps
        .iii
        .call(CallRequest {
            function_id: APPROVAL_EVALUATE_ID.to_string(),
            payload: approval_probe_payload(session_id, target, namespace, asked, limited),
            action: None,
            timeout_ms: Some(deps.cfg().await.dispatch_timeout_ms),
        })
        .await;
    let resp = match resp {
        Ok(v) => v,
        Err(e) => {
            let msg = e.to_string();
            if !gated && is_function_absent(&msg) {
                tracing::debug!(target, "approval-gate absent; no approval probe");
                return Ok(Verdict::Allow);
            }
            return Err(msg);
        }
    };
    if arguments.is_none() {
        return Err(UNKNOWN.into());
    }
    match resp.get("verdict").and_then(Value::as_str) {
        Some("allow") => Ok(Verdict::Allow),
        Some(other) => Ok(Verdict::Withheld {
            verdict: other.to_string(),
            reason: resp
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("no reason given")
                .to_string(),
        }),
        None => Err("the approval gate returned no verdict".to_string()),
    }
}

/// A scaffold that starts runs compose::add inside the ide, where no approval
/// hook sees it. So the turn asks the approval gate about compose::add for
/// this session first; anything but `allow` is a start this turn cannot have
/// (files only, or refused), and the agent's own compose::add then goes
/// through the gate, held for a human like any other. Policy is the
/// dispatch gate's (`call::scaffold_start_gate`).
pub(crate) async fn scaffold_start_approval(
    deps: &Deps,
    policy: &CompiledPolicy,
    function_id: &str,
    arguments: &Value,
    session_id: &str,
) -> call::StartGate {
    let adds = crate::limits::also_calls(function_id, arguments, None);
    let Some(adds) = adds.filter(|adds| policy.allows(adds)) else {
        return call::StartGate::Pass;
    };
    let limited = policy.asks();
    let nothing = json!({});
    let verdict = approval_verdict(deps, adds, None, session_id, Some(&nothing), limited).await;
    start_after_approval(arguments, verdict)
}

/// The turn's decision on a starting scaffold, given what the approval gate
/// said about its compose::add.
fn start_after_approval(arguments: &Value, verdict: Result<Verdict, String>) -> call::StartGate {
    let why = match verdict {
        Ok(Verdict::Allow) => return call::StartGate::Pass,
        Ok(Verdict::Withheld { verdict, reason }) => {
            format!("its compose::add is `{verdict}` for this session ({reason})")
        }
        Err(problem) => {
            format!("the approval gate could not be asked about its compose::add ({problem})")
        }
    };
    call::start_refused(
        arguments,
        &why,
        "Then send its compose_add to compose::add yourself: that call goes through approval, \
         where a human can allow it.",
    )
}

/// The function a starting `coder::scaffold-worker` runs inside the ide.
pub(crate) const COMPOSE_ADD_ID: &str = "compose::add";

/// An observer-delivered call runs with no namespace, so both namespace fields
/// are its implicit one: a grant stored with a namespace still matches. An
/// observed function has the one it is observed in.
fn approval_probe_payload(
    session_id: &str,
    target: &str,
    namespace: Option<&str>,
    arguments: &Value,
    limited: bool,
) -> Value {
    let implicit = crate::clients::engine::resolve_namespace(target, None);
    json!({
        "session_id": session_id,
        "function_id": target,
        "arguments": arguments,
        "namespace": namespace.unwrap_or(&implicit),
        "implicit_namespace": implicit,
        "limited": limited,
    })
}

/// Distinguish "no approval worker registered" from a real failure. The engine
/// reports an unregistered id rather than a transport problem, and only that
/// case is safe to treat as open.
fn is_function_absent(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    e.contains("function_not_found")
        || e.contains("not found")
        || e.contains("no worker")
        || e.contains("unregistered")
}

/// The Compose supervisor's namespace (`III_COMPOSE_NAMESPACE`), if set.
pub(crate) fn compose_namespace() -> Option<String> {
    let namespace = std::env::var(COMPOSE_NAMESPACE_ENV).ok()?;
    let namespace = namespace.trim();
    (!namespace.is_empty()).then(|| namespace.to_string())
}

/// Where an observed function is hosted, as far as the engine could say.
struct SourceHost {
    /// The namespace the observer names; `None` resolves like a call (this
    /// worker's namespace).
    namespace: Option<String>,
    /// The namespaces checked when no worker hosts the function anywhere
    /// yet; empty when it was found or the probe could not answer.
    unhosted_in: Vec<String>,
}

impl SourceHost {
    /// Loud advisory when NOTHING currently hosts the observed function: the
    /// observer is accepted engine-side but stays `pending` and cannot
    /// deliver until a worker registers the function. Without this the
    /// response reads "CREATED" and the owner sleeps forever on an observer
    /// that was never live (console-04e02cb7 postmortem).
    fn parked_note(&self, function_id: &str) -> Option<String> {
        if self.unhosted_in.is_empty() {
            return None;
        }
        Some(format!(
            "warning: OBSERVING but currently PENDING — no connected worker hosts `{function_id}` \
             (checked namespace(s): {}). Nothing can deliver to this observer until a worker \
             registers the function; it then activates automatically. If its worker should be \
             running (e.g. the state worker for `state::on-changed`), start it.",
            self.unhosted_in.join(", ")
        ))
    }
}

/// An observer reads the calls of its source that other workers make, and its own
/// session's and descendants': what no agent may call (credential and private
/// state accessors), no agent observes, and an agent observes only what its
/// policy allows.
fn may_observe(
    policy: &CompiledPolicy,
    namespace: Option<&str>,
    function_id: &str,
) -> Result<(), HarnessError> {
    reject_forbidden_source(function_id)?;
    if agent_call_forbidden(function_id) {
        return Err(HarnessError::InvalidRequest(format!(
            "`{function_id}` is not available to agents, including as an observed function"
        )));
    }
    if crate::bindings::is_unobservable_source(function_id) {
        return Err(HarnessError::InvalidRequest(format!(
            "`{function_id}` is not observable: the router relays every session's model call to it"
        )));
    }
    authorize_source(policy, namespace, function_id)
}

/// Where a conversation with `policy` observes the source of `req`, by the same
/// rules, or why it doesn't.
pub(crate) async fn source_of(
    deps: &Deps,
    policy: &CompiledPolicy,
    req: &ObserveRequest,
) -> Result<SourceSpec, HarnessError> {
    validate_object("args", &req.args)?;
    validate_object("filters", &req.filters)?;
    // `handle` asks for the right to read that session, and its delivery once
    // more. Nothing does here.
    if req.function_id == crate::finished::ON_SESSION_FINISHED_FN {
        return Err(HarnessError::InvalidRequest(format!(
            "`{}` is for the agent to observe, in a turn",
            req.function_id
        )));
    }
    may_observe(policy, explicit_namespace(req), &req.function_id)?;
    let host = resolve_source_namespace(deps, req).await;
    authorize_source(policy, host.namespace.as_deref(), &req.function_id)?;
    Ok(source_at(req, host.namespace))
}

fn source_at(req: &ObserveRequest, namespace: Option<String>) -> SourceSpec {
    SourceSpec {
        function_id: req.function_id.clone(),
        namespace,
        args: (!req.args.is_null()).then(|| req.args.clone()),
        filters: (!req.filters.is_null()).then(|| req.filters.clone()),
    }
}

/// Refuse observing `function_id` in `namespace` (its implicit one when none)
/// unless the policy allows calling it there.
pub(crate) fn authorize_source(
    policy: &CompiledPolicy,
    namespace: Option<&str>,
    function_id: &str,
) -> Result<(), HarnessError> {
    let allowed = match namespace {
        Some(namespace) => policy.allows_in(namespace, function_id),
        None => policy.allows(function_id),
    };
    if allowed {
        return Ok(());
    }
    Err(HarnessError::InvalidRequest(format!(
        "observing `{function_id}` is not permitted by this session's dispatch policy: an \
         observer reads the calls of the function it observes, so the policy must allow \
         `{function_id}`"
    )))
}

/// The namespace the agent named for the source, blank meaning none.
fn explicit_namespace(req: &ObserveRequest) -> Option<&str> {
    req.namespace
        .as_deref()
        .map(str::trim)
        .filter(|namespace| !namespace.is_empty())
}

/// Resolve the source namespace: the agent's explicit one, else the first of
/// this harness's namespace, `default` and Compose's that hosts the function.
/// When none does yet, the observer waits in this harness's namespace
/// (Compose's for a `compose::*` function). A probe error that is not a
/// definitive NOT_FOUND stops probing and waits there too, so the binding
/// always names the namespace the policy was checked in.
async fn resolve_source_namespace(deps: &Deps, req: &ObserveRequest) -> SourceHost {
    if let Some(namespace) = explicit_namespace(req) {
        return SourceHost {
            namespace: Some(namespace.to_string()),
            unhosted_in: Vec::new(),
        };
    }
    let own = deps.iii.namespace();
    let compose = compose_namespace();
    let candidates = source_namespace_candidates(own.as_deref(), compose.as_deref());
    let timeout_ms = deps.cfg().await.dispatch_timeout_ms;
    for namespace in &candidates {
        let probe = deps
            .iii
            .call(CallRequest {
                function_id: FUNCTIONS_INFO_ID.to_string(),
                payload: json!({ "function_id": req.function_id, "namespace": namespace }),
                action: None,
                timeout_ms: Some(timeout_ms),
            })
            .await;
        match probe {
            Ok(info) if !info.is_null() => {
                return SourceHost {
                    namespace: Some(namespace.clone()),
                    unhosted_in: Vec::new(),
                };
            }
            Ok(_) => {}
            Err(e) if e.to_string().contains("NOT_FOUND") => {}
            Err(_) => {
                return SourceHost {
                    namespace: waiting_namespace(&req.function_id, own, compose),
                    unhosted_in: Vec::new(),
                };
            }
        }
    }
    SourceHost {
        namespace: waiting_namespace(&req.function_id, own, compose),
        unhosted_in: candidates,
    }
}

/// Where an observer waits when no probe found its source: Compose's
/// namespace for a `compose::*` function, else this harness's.
fn waiting_namespace(
    function_id: &str,
    own: Option<String>,
    compose: Option<String>,
) -> Option<String> {
    if function_id.starts_with("compose::") {
        compose.or(own)
    } else {
        own
    }
}

/// The namespaces an unqualified observe looks in, in order: this harness's,
/// `default`, then Compose's.
fn source_namespace_candidates(own: Option<&str>, compose: Option<&str>) -> Vec<String> {
    let mut namespaces: Vec<String> = Vec::new();
    for namespace in [own, Some("default"), compose].into_iter().flatten() {
        if !namespaces.iter().any(|seen| seen == namespace) {
            namespaces.push(namespace.to_string());
        }
    }
    namespaces
}

fn ok_result<T: Serialize>(value: &T) -> ResultData {
    let details = serde_json::to_value(value).unwrap_or(Value::Null);
    ResultData {
        content: vec![ContentBlock::text(
            serde_json::to_string(&details).unwrap_or_default(),
        )],
        is_error: false,
        details,
    }
}

fn error_result(msg: String) -> ResultData {
    ResultData {
        content: vec![ContentBlock::text(msg.clone())],
        is_error: true,
        details: json!({ "error": msg }),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `conditions[].config` IS the condition's `condition_config`; wrapping it
    /// once more made a barrier fail every fire with "missing field `id`".
    /// Only the wrapped-only shape is refused: extra flat keys still work.
    #[test]
    fn a_condition_config_wrapped_in_condition_config_is_refused() {
        let wrapped = json!({ "condition_config": { "id": "b", "expect": ["done-00"] } });
        match check_condition_config(Some(&wrapped)) {
            Err(HarnessError::InvalidRequest(msg)) => {
                assert!(msg.contains("not wrapped in condition_config"), "{msg}")
            }
            other => panic!("wrapped-only config accepted: {other:?}"),
        }
        let flat = json!({ "id": "b", "expect": ["done-00"] });
        assert!(check_condition_config(Some(&flat)).is_ok());
        let flat_plus =
            json!({ "id": "b", "expect": ["done-00"], "condition_config": { "id": "b" } });
        assert!(check_condition_config(Some(&flat_plus)).is_ok());
        assert!(check_condition_config(None).is_ok());
    }

    fn req(body: Value) -> ObserveRequest {
        serde_json::from_value(body).unwrap()
    }

    fn state_filters(scope: Option<&str>, key: Option<&str>) -> Value {
        let mut filters = json!({});
        if let Some(scope) = scope {
            filters["input.scope"] = json!({ "$eq": scope });
        }
        if let Some(key) = key {
            filters["input.key"] = json!({ "$eq": key });
        }
        filters
    }

    fn state(scope: Option<&str>, key: Option<&str>) -> Value {
        json!({ "function_id": STATE_ON_CHANGED_FN, "filters": state_filters(scope, key) })
    }

    /// An unqualified observe looks home-first: this harness's namespace,
    /// then `default`, then Compose's — each once.
    #[test]
    fn unqualified_sources_resolve_home_then_default_then_compose() {
        assert_eq!(
            source_namespace_candidates(Some("project"), Some("compose-host")),
            vec!["project", "default", "compose-host"]
        );
        assert_eq!(source_namespace_candidates(None, None), vec!["default"]);
        assert_eq!(
            source_namespace_candidates(Some("default"), Some("default")),
            vec!["default"]
        );
    }

    /// An unresolved source (nothing hosts it yet, or a probe failed) waits
    /// in a named namespace, so the second policy check sees where it runs.
    #[test]
    fn an_unresolved_source_waits_in_a_named_namespace() {
        let ns = |s: &str| Some(s.to_string());
        assert_eq!(
            waiting_namespace(
                "compose::on-operation-progress",
                ns("project"),
                ns("compose-host")
            ),
            ns("compose-host")
        );
        assert_eq!(
            waiting_namespace("compose::on-operation-progress", ns("project"), None),
            ns("project")
        );
        assert_eq!(
            waiting_namespace("state::on-changed", ns("project"), ns("compose-host")),
            ns("project")
        );
    }

    #[test]
    fn a_parked_note_names_every_namespace_checked() {
        let host = SourceHost {
            namespace: Some("project".into()),
            unhosted_in: vec!["project".into(), "default".into()],
        };
        let note = host.parked_note("state::on-changed").unwrap();
        assert!(note.contains("PENDING"), "{note}");
        assert!(note.contains("project, default"), "{note}");
        let found = SourceHost {
            namespace: Some("default".into()),
            unhosted_in: Vec::new(),
        };
        assert!(found.parked_note("state::on-changed").is_none());
    }

    /// An agent may gate itself and its own `<session>-` children; anything
    /// else is out of scope. No patterns → just itself.
    #[test]
    fn post_turn_scope_is_self_or_own_children() {
        assert_eq!(
            validate_post_turn_scope("run-1", None).unwrap(),
            vec!["run-1"]
        );
        assert_eq!(
            validate_post_turn_scope("run-1", Some(vec![])).unwrap(),
            vec!["run-1"]
        );
        assert_eq!(
            validate_post_turn_scope("run-1", Some(vec!["run-1".into(), "run-1-child-*".into()]))
                .unwrap(),
            vec!["run-1", "run-1-child-*"]
        );
        // Foreign session, sibling prefix without the dash, and wildcards
        // outside the namespace are refused.
        assert!(validate_post_turn_scope("run-1", Some(vec!["other".into()])).is_err());
        assert!(validate_post_turn_scope("run-1", Some(vec!["run-10".into()])).is_err());
        assert!(validate_post_turn_scope("run-1", Some(vec!["*".into()])).is_err());
    }

    /// A refused FOREIGN pattern that carries the spawn `-child-` convention
    /// is a prompt written for another session (a copied example, an
    /// e2e-authored prompt pasted into a console chat). Still refused — but
    /// the error names the exact in-scope substitution, exact tail included,
    /// so the model's retry is mechanical. A foreign id without the
    /// convention gets no guess.
    #[test]
    fn out_of_scope_child_pattern_names_the_substitution() {
        let err = validate_post_turn_scope("console-2c21", Some(vec!["e2e_12ac-child-1".into()]))
            .unwrap_err();
        assert!(err.contains("out of scope"), "refusal must stand: {err}");
        assert!(
            err.contains("use `console-2c21-child-1`"),
            "the substitution must be spelled out: {err}"
        );

        let glob =
            validate_post_turn_scope("run-1", Some(vec!["other-child-*".into()])).unwrap_err();
        assert!(
            glob.contains("use `run-1-child-*`"),
            "the glob tail must survive the substitution: {glob}"
        );

        let plain = validate_post_turn_scope("run-1", Some(vec!["other".into()])).unwrap_err();
        assert!(
            !plain.contains("another session's child"),
            "no substitution guess without the child convention: {plain}"
        );
    }

    /// Turn events are not agent-observable in ANY shape — a child's end
    /// reaches its parent through the harness-owned `harness::child-report`
    /// observer, never through an observer on its turns. The guard runs before target resolution, so notify, call,
    /// and would-be spawn shapes all hit it. The timer is the one exception.
    #[test]
    fn turn_events_are_not_observable_in_any_shape() {
        for id in [
            crate::events::ON_TURN_STARTED_FN,
            crate::events::ON_TURN_COMPLETED_FN,
            crate::hooks::ON_PRE_GENERATE_FN,
            "harness::notify_agent",
            "harness::child-report",
        ] {
            let err = reject_forbidden_source(id).unwrap_err().to_string();
            assert!(err.contains("not agent-observable"), "{id}: {err}");
            assert!(
                err.contains("except a success when its spawn result said only a failed end")
                    && err.contains("no report will come"),
                "{id}: {err}"
            );
            assert!(
                err.contains("Observe what the work WRITES instead: the state keys"),
                "{id} must point at the medium instead: {err}"
            );
            assert!(
                err.contains("`harness::on-session-finished`")
                    && err.contains("\"args\": { \"session_id\": \"<session>\" }")
                    && err.contains("at once when it had finished before"),
                "{id} must name the event of another session's end: {err}"
            );
            assert!(
                err.contains("BEFORE `harness::spawn`")
                    && err.contains("\"function_id\": \"state::on-changed\"")
                    && err.contains("\"input.key\": { \"$eq\""),
                "{id} must show a valid child-wait observe: {err}"
            );
        }
        assert!(reject_forbidden_source(STATE_ON_CHANGED_FN).is_ok());
        assert!(reject_forbidden_source("database::on-row-changed").is_ok());
        assert!(reject_forbidden_source(CRON_ON_TICK_FN).is_ok());
        assert!(reject_forbidden_source(crate::timer::ON_TIMER_FN).is_ok());
        assert!(reject_forbidden_source(crate::finished::ON_SESSION_FINISHED_FN).is_ok());
    }

    #[test]
    fn a_filter_on_another_sessions_end_sees_the_outcome_and_not_the_words() {
        let with = |filters: Value| {
            reject_filters_on_words(&req(json!({
                "function_id": crate::finished::ON_SESSION_FINISHED_FN,
                "args": { "session_id": "s_other" },
                "filters": filters,
            })))
        };
        let failed = json!({ "input.outcome": { "$eq": "failed" } });
        for allowed in [
            json!({}),
            failed.clone(),
            json!({ "input.already": { "$eq": false }, "input.finished_at": { "$gt": 1 } }),
            json!({ "input.session_id": { "$eq": "s_other" } }),
            json!({ "$or": [failed, { "$not": { "input.already": { "$eq": true } } }] }),
        ] {
            assert!(with(allowed.clone()).is_ok(), "{allowed}");
        }
        let word = json!({ "$prefix": "yes" });
        for refused in [
            json!({ "input.result": word }),
            json!({ "input.title": word }),
            json!({ "input.reason": word }),
            json!({ "input.turn_id": word }),
            json!({ "input.added_later": word }),
            json!({ "input": { "$exists": true } }),
            json!({ "input.result.verdict": word }),
            json!({ "input .result": word }),
            json!({ "input.outcome.x": word }),
            json!({ "output.result": word }),
            json!({ "caller.worker_name": word }),
            json!({ "input.outcome": { "$eq": "failed" }, "input.result": word }),
            json!({ "$and": [{ "input.outcome": { "$eq": "failed" } }, { "input.result": word }] }),
            json!({ "$not": { "$or": [{ "input.result": word }] } }),
            json!({ "$and": { "input.result": word } }),
            json!({ "$or": ["input.result"] }),
        ] {
            let error = with(refused.clone())
                .expect_err(&refused.to_string())
                .to_string();
            assert!(error.contains("`conditions`"), "{error}");
        }
        // Any other function's filters are as before.
        let other =
            req(json!({ "function_id": "state::on-changed", "filters": { "input.result": word } }));
        assert!(reject_filters_on_words(&other).is_ok());
    }

    #[test]
    fn a_session_waits_for_anothers_end_without_a_deadline_and_never_for_its_own() {
        let other = req(json!({
            "function_id": crate::finished::ON_SESSION_FINISHED_FN,
            "args": { "session_id": "s_other" },
        }));
        assert!(reject_own_end(&other, "s_me").is_ok());
        assert!(reject_own_end(&other, "s_other").is_err());
        assert!(effective_once(&other));
        assert_eq!(default_observer_deadline(&other, true, 0), None);
    }

    #[test]
    fn state_catchall_advisory_flags_keyless_state_observers() {
        // Scope without key: the trade-off, naming the scope — NOT a push to
        // add a key. Run 7 read the old push as an instruction, pinned an
        // exact key, and its per-event unique keys then matched nothing.
        let note = state_catchall_advisory(&req(state(Some("run-1"), None)), false);
        let note = note.as_deref().unwrap_or("");
        assert!(note.contains("run-1"), "got: {note}");
        assert!(note.contains("no `input.key` filter"), "got: {note}");
        assert!(
            note.contains("RIGHT shape when producers write one unique key per event"),
            "the legitimate scope-only design must be endorsed: {note}"
        );
        assert!(
            note.contains("ONLY if every producer writes that exact key"),
            "adding a key must be conditioned on the producers: {note}"
        );
        // No scope AND no key: the global catch-all, still warned hard.
        let note = state_catchall_advisory(&req(state(None, None)), false);
        assert!(note.as_deref().unwrap_or("").contains("EVERY scope"));
        // A key filter silences it, with or without scope.
        for once in [false, true] {
            assert!(
                state_catchall_advisory(&req(state(Some("run-1"), Some("change"))), once).is_none()
            );
            assert!(state_catchall_advisory(&req(state(None, Some("change"))), once).is_none());
            // Other functions are not advised on.
            assert!(
                state_catchall_advisory(&req(json!({ "function_id": CRON_ON_TICK_FN })), once)
                    .is_none()
            );
        }
    }

    /// The fan-in wave shape (MOT-5408): a scope-only one-shot observer gated by
    /// `state::barrier` with a lifecycle deadline. It delivers one reaction,
    /// on the write the barrier allows, and the deadline already turns
    /// silence into a notice, so neither advisory has anything true to say.
    #[test]
    fn a_barrier_gated_one_shot_observer_with_a_deadline_gets_no_advisory() {
        let wave = req(json!({
            "function_id": STATE_ON_CHANGED_FN,
            "filters": state_filters(Some("run-r1-w1"), None),
            "conditions": [{
                "function_id": "state::barrier",
                "config": { "id": "run-r1-w1", "expect": ["KAN-12", "KAN-13"], "carry": "/event_type" }
            }],
            "lifecycle": { "expires_in_ms": 1_260_000 }
        }));
        let once = effective_once(&wave);
        assert!(once, "an observer that notifies defaults to one-shot");
        let has_deadline = resolved_expires_at(wave.lifecycle.as_ref(), 0).is_some();
        assert!(has_deadline, "expires_in_ms resolves to a deadline");
        assert!(state_catchall_advisory(&wave, once).is_none());
    }

    #[test]
    fn a_keyless_one_shot_state_observer_is_told_which_write_wins() {
        let barrier = |expect: serde_json::Value| json!([{ "function_id": "state::barrier", "config": { "id": "b", "expect": expect } }]);
        let with_conditions = |scope: Option<&str>, conditions: Value| {
            let mut body = state(scope, None);
            body["conditions"] = conditions;
            req(body)
        };
        // No condition: the first write of any key removes it.
        let note = state_catchall_advisory(&req(state(Some("run-1"), None)), true);
        let note = note.as_deref().unwrap_or("");
        assert!(note.contains("FIRST write of ANY key"), "got: {note}");
        assert!(note.contains("run-1"), "got: {note}");
        assert!(
            !note.contains("every matching write"),
            "a one-shot is removed on its first delivery: {note}"
        );
        assert!(!note.contains("passes its conditions"), "got: {note}");
        // A count barrier counts ANY key, so a stray write can still complete
        // it: the note stays, naming the gate.
        let note =
            state_catchall_advisory(&with_conditions(Some("run-1"), barrier(json!(3))), true);
        let note = note.as_deref().unwrap_or("");
        assert!(note.contains("that passes its conditions"), "got: {note}");
        assert!(note.contains("`expect` array"), "got: {note}");
        // No scope: conditions or not, every write anywhere reaches it.
        for conditions in [json!([]), barrier(json!(["a"]))] {
            let note = state_catchall_advisory(&with_conditions(None, conditions), true);
            assert!(note.as_deref().unwrap_or("").contains("ANY scope"));
        }
        // Standing: a named barrier does not silence it, and the reaction is
        // per write the conditions allow.
        let note = state_catchall_advisory(
            &with_conditions(Some("run-1"), barrier(json!(["a"]))),
            false,
        );
        let note = note.as_deref().unwrap_or("");
        assert!(
            note.contains("every matching write that passes its conditions"),
            "got: {note}"
        );
    }

    #[test]
    fn only_a_one_shot_observer_that_can_wait_forever_gets_the_default_deadline() {
        let now = 1_000;
        let default = Some(now + DEFAULT_OBSERVER_EXPIRY_MS);
        let deadline = |body: Value| {
            let request = req(body);
            default_observer_deadline(&request, effective_once(&request), now)
        };
        assert_eq!(deadline(state(Some("run"), Some("done"))), default);
        assert_eq!(
            deadline(json!({ "function_id": "shell::on-job-finished", "args": { "job_id": "j" } })),
            default
        );
        // Standing observers are meant to last: an explicit `once: false`, a
        // call target's default, and a cron's.
        assert_eq!(
            deadline(json!({ "function_id": "state::on-changed", "once": false })),
            None
        );
        assert_eq!(
            deadline(json!({
                "function_id": "state::on-changed",
                "target": { "function_id": "state::set" },
            })),
            None
        );
        assert_eq!(deadline(json!({ "function_id": CRON_ON_TICK_FN })), None);
        // A timer or a one-shot cron fires by itself, maybe past the default.
        assert_eq!(
            deadline(json!({
                "function_id": crate::timer::ON_TIMER_FN,
                "args": { "in_ms": 3_600_000 },
            })),
            None
        );
        assert_eq!(
            deadline(json!({ "function_id": CRON_ON_TICK_FN, "once": true })),
            None
        );
    }

    #[test]
    fn the_tool_contract_states_the_default_deadline() {
        assert_eq!(
            DEFAULT_OBSERVER_EXPIRY_MS, 600_000,
            "10 minutes in the text"
        );
        assert!(OBSERVE_TOOL_DESC.contains("expires after 10 minutes"));
        assert!(
            default_deadline_advisory(
                &req(state(None, Some("k"))),
                DEFAULT_OBSERVER_EXPIRY_MS,
                true
            )
            .contains("10 minutes")
        );
        // A leaf's cap below the default is what the note must state, and a leaf
        // cannot unobserve, so it must not be told to.
        let leaf = default_deadline_advisory(&req(state(None, Some("k"))), 120_000, false);
        assert!(leaf.contains("expires in 2 minutes"), "got: {leaf}");
        assert!(!leaf.contains("unobserve"), "got: {leaf}");
    }

    #[test]
    fn default_deadline_advisory_names_the_exact_key_for_state_observers() {
        let note = default_deadline_advisory(
            &req(state(Some("run-1"), Some("report_ready"))),
            DEFAULT_OBSERVER_EXPIRY_MS,
            true,
        );
        assert!(note.contains("run-1/report_ready"), "got: {note}");
        // The discovery-run failure mode, named: a DATABASE table with the
        // watched name does not fire a state observer.
        assert!(
            note.contains("database table or row with the same name does NOT"),
            "the medium sentence is the advisory's whole point: {note}"
        );
        assert!(note.contains("expires_in_ms"), "got: {note}");
        // Every state write fires it, compare-and-set and update included
        // (the state worker calls state::on-changed for each of them).
        for write in [
            "state::set",
            "state::update",
            "state::compare-and-set",
            "state::delete",
        ] {
            assert!(note.contains(write), "{write} missing: {note}");
        }
        assert!(
            !note.contains("passes its conditions"),
            "no condition, no gate: {note}"
        );
        // A condition gates the notification: say so.
        let mut gated = state(Some("run-1"), Some("report_ready"));
        gated["conditions"] =
            json!([{ "function_id": "state::barrier", "config": { "id": "b", "expect": ["a"] } }]);
        let gated = default_deadline_advisory(&req(gated), DEFAULT_OBSERVER_EXPIRY_MS, true);
        assert!(gated.contains("that passes its conditions"));
        assert!(
            gated.contains("outlast the whole fan-in"),
            "a barrier misses writes while nothing is observing: {gated}"
        );
        // Following the note must not leave a twin observer.
        assert!(note.contains("unobserve this observer"), "got: {note}");
        // Any other observer hears only about its deadline.
        let job = default_deadline_advisory(
            &req(json!({ "function_id": "shell::on-job-finished" })),
            DEFAULT_OBSERVER_EXPIRY_MS,
            true,
        );
        assert!(job.contains("expires_in_ms"), "got: {job}");
        assert!(!job.contains("database"), "got: {job}");
    }

    #[test]
    fn standing_binding_advisory_notes_non_once_only() {
        let mk = |function_id: &str| {
            req(json!({
                "function_id": function_id,
                "target": { "function_id": "state::set" },
            }))
        };
        // The leak shape: a state kickoff observed without once.
        let note = standing_binding_advisory(&mk(STATE_ON_CHANGED_FN), false);
        assert!(note.as_deref().unwrap_or("").contains("STANDING"));
        // once removes itself.
        assert!(standing_binding_advisory(&mk(STATE_ON_CHANGED_FN), true).is_none());
        assert!(standing_binding_advisory(&mk(CRON_ON_TICK_FN), true).is_none());
    }

    /// MOT-5449: an observer that notifies and is asked to stand (`once: false`) has no call to re-run;
    /// its cost is a paid turn per event, and one-shot is its default, not
    /// something to tell it to pass.
    #[test]
    fn a_standing_notifying_observer_is_not_told_it_is_a_call_binding() {
        let mk = |lifecycle: Value| {
            let mut v = state(Some("run-1"), None);
            if !lifecycle.is_null() {
                v["lifecycle"] = lifecycle;
            }
            req(v)
        };
        let note = standing_binding_advisory(&mk(Value::Null), false);
        let note = note.as_deref().unwrap_or("");
        assert!(note.contains("NOTIFIES and is STANDING"), "got: {note}");
        assert!(note.contains("paid turn"), "got: {note}");
        assert!(
            !note.contains("call"),
            "a notifying observer has no call: {note}"
        );
        // A lifecycle bound already stops it notifying forever.
        assert!(standing_binding_advisory(&mk(json!({ "max_fires": 3 })), false).is_none());
        assert!(
            standing_binding_advisory(&mk(json!({ "expires_in_ms": 60_000 })), false).is_none()
        );
    }

    /// Both discovery runs created a recurring cron with no lifecycle and
    /// left it firing past their own teardown claims — an unbounded cron is
    /// never what an agent meant, so it gets a warning of its own.
    #[test]
    fn an_unbounded_recurring_cron_is_warned() {
        let mk = |lifecycle: Value| {
            let mut v = json!({
                "function_id": CRON_ON_TICK_FN,
                "args": { "expression": "0 */10 * * * *" },
                "target": { "function_id": "state::set" },
            });
            if !lifecycle.is_null() {
                v["lifecycle"] = lifecycle;
            }
            req(v)
        };
        let note = standing_binding_advisory(&mk(Value::Null), false);
        let note = note.as_deref().unwrap_or("");
        assert!(note.contains("UNBOUNDED"), "got: {note}");
        assert!(
            note.contains("0 */10 * * * *"),
            "the expression is named: {note}"
        );
        assert!(note.contains("CREATED"), "redo-thrash guard: {note}");
        assert!(
            note.contains("harness::on-timer") && note.contains("once: true"),
            "both deadline fixes are named: {note}"
        );
        // Any lifecycle bound silences it — bounded recurrence is deliberate.
        assert!(standing_binding_advisory(&mk(json!({ "max_fires": 6 })), false).is_none());
        assert!(
            standing_binding_advisory(&mk(json!({ "expires_in_ms": 3_600_000 })), false).is_none()
        );
    }

    /// `{ in_ms }` resolves to an absolute `at` BEFORE the observer is
    /// created — a relative countdown replayed after a restart would silently
    /// restart from zero. And the nonsense shapes fail loudly when observing.
    #[test]
    fn timer_observers_resolve_relative_and_refuse_nonsense() {
        let mk = |args: Value, once: Option<bool>| {
            let mut v = json!({ "function_id": crate::timer::ON_TIMER_FN, "args": args });
            if let Some(o) = once {
                v["once"] = json!(o);
            }
            req(v)
        };
        let now = crate::types::message::AgentMessage::now_ms();

        let mut rel = mk(json!({ "in_ms": 600_000 }), None);
        resolve_timer_request(&mut rel).unwrap();
        let at = rel.args["at"].as_i64().unwrap();
        assert!(
            (at - now - 600_000).abs() < 5_000,
            "at ≈ now + in_ms, got {at}"
        );
        assert!(
            rel.args.get("in_ms").is_none(),
            "args are normalized to `at` only"
        );
        assert!(effective_once(&rel), "a timer defaults to once");

        let err = resolve_timer_request(&mut mk(json!({ "in_ms": 1000 }), Some(false)))
            .unwrap_err()
            .to_string();
        assert!(err.contains("exactly once"), "got: {err}");

        // Epoch-seconds (1000× off) reads as deep past — named, not scheduled.
        let err = resolve_timer_request(&mut mk(json!({ "at": now / 1000 }), None))
            .unwrap_err()
            .to_string();
        assert!(err.contains("MILLISECONDS"), "got: {err}");

        let err = resolve_timer_request(&mut mk(
            json!({ "at": now + crate::timer::MAX_TIMER_MS + 60_000 }),
            None,
        ))
        .unwrap_err()
        .to_string();
        assert!(err.contains("7 days"), "got: {err}");

        let err = resolve_timer_request(&mut mk(json!({ "at": now + 5000, "in_ms": 5000 }), None))
            .unwrap_err()
            .to_string();
        assert!(err.contains("not both"), "got: {err}");

        // A whole-number float resolves like the integer; a fractional one is refused.
        let mut float = mk(json!({ "in_ms": 2_440_000.0 }), None);
        resolve_timer_request(&mut float).unwrap();
        let at = float.args["at"].as_i64().unwrap();
        assert!((at - now - 2_440_000).abs() < 5_000, "got {at}");
        let mut abs = mk(json!({ "at": (now + 60_000) as f64 }), None);
        resolve_timer_request(&mut abs).unwrap();
        assert_eq!(abs.args["at"], json!(now + 60_000));
        let err = resolve_timer_request(&mut mk(json!({ "in_ms": 1500.5 }), None))
            .unwrap_err()
            .to_string();
        assert!(err.contains("`in_ms`"), "got: {err}");
        let err = resolve_timer_request(&mut mk(json!({ "in_ms": 1e30 }), None))
            .unwrap_err()
            .to_string();
        assert!(err.contains("`in_ms`"), "got: {err}");

        // Other functions pass through untouched.
        let mut cron = req(json!({
            "function_id": CRON_ON_TICK_FN,
            "args": { "expression": "0 * * * * *" }
        }));
        resolve_timer_request(&mut cron).unwrap();
        assert_eq!(cron.args["expression"], json!("0 * * * * *"));
    }

    /// The run-3 lesson: notes must SAY the observer was created, or a
    /// warning reads as a redo order and the model starts over.
    #[test]
    fn composed_notes_lead_with_the_outcome() {
        assert!(compose_note(vec![], true).is_none());
        let note = compose_note(vec!["warning: x.".into(), "note: y.".into()], true).unwrap();
        assert!(note.starts_with("observer CREATED"), "got: {note}");
        assert!(note.contains("rather than starting over"), "got: {note}");
        assert!(note.contains("warning: x.") && note.contains("note: y."));
        assert!(note.contains("unobserve it"), "got: {note}");
        // A leaf is denied unobserve, so the note must not offer it.
        let leaf = compose_note(vec!["note: y.".into()], false).unwrap();
        assert!(!leaf.contains("unobserve"), "got: {leaf}");
    }

    /// The barrier-observed-late shape: a keyed state observer is checkable for
    /// a pre-existing value when it is created; the note explains no-replay.
    #[test]
    fn prewritten_key_advisory_targets_keyed_state_observers() {
        assert_eq!(
            watched_state_key(&req(state(Some("run"), Some("done")))),
            Some(("run", "done"))
        );
        // Keyless and non-state shapes are never probed.
        assert!(watched_state_key(&req(state(Some("run"), None))).is_none());
        assert!(
            watched_state_key(&req(json!({
                "function_id": CRON_ON_TICK_FN,
                "filters": state_filters(Some("run"), Some("done")),
            })))
            .is_none()
        );

        let note = prewritten_key_note("receiving_events", "done");
        assert!(note.contains("receiving_events/done"), "got: {note}");
        assert!(note.contains("do not replay"), "got: {note}");
        assert!(
            note.contains("BEFORE starting them"),
            "the ordering rule is the fix: {note}"
        );
    }

    /// The default-by-shape matrix — the semantic that killed three of five
    /// discovery runs when one rule covered everything. An observer that notifies parks and
    /// must not silently observe again; a call binding is per-event and must not silently
    /// retire at delivery one.
    #[test]
    fn once_defaults_by_shape() {
        let call = json!({ "function_id": "state::set" });

        // Notifying observers (no target): once.
        assert!(effective_once(&req(state(None, None))));
        assert!(effective_once(&req(json!({
            "function_id": "database::on-row-changed",
            "args": { "db": "primary" }
        }))));

        // Call bindings: STANDING.
        assert!(!effective_once(&req(json!({
            "function_id": "database::on-row-changed",
            "target": call,
        }))));

        // Cron recurring, timer once — by definition, regardless of target.
        assert!(!effective_once(&req(
            json!({ "function_id": CRON_ON_TICK_FN })
        )));
        assert!(!effective_once(&req(json!({
            "function_id": CRON_ON_TICK_FN,
            "target": call,
        }))));
        assert!(effective_once(&req(json!({
            "function_id": crate::timer::ON_TIMER_FN,
            "target": call,
        }))));

        // Explicit always wins, in both directions.
        assert!(effective_once(&req(
            json!({ "function_id": CRON_ON_TICK_FN, "once": true })
        )));
        assert!(!effective_once(&req(
            json!({ "function_id": STATE_ON_CHANGED_FN, "once": false })
        )));
        assert!(effective_once(&req(json!({
            "function_id": STATE_ON_CHANGED_FN,
            "target": call,
            "once": true,
        }))));
        assert!(effective_once(&req(json!({
            "function_id": STATE_ON_CHANGED_FN,
            "target": call,
            "lifecycle": { "once": true },
        }))));
        assert!(!effective_once(&req(json!({
            "function_id": STATE_ON_CHANGED_FN,
            "lifecycle": { "once": false },
        }))));
    }

    /// Prevents: an agent that calls the event it should observe, and gives up
    /// because it reads that it may not.
    #[test]
    fn an_event_that_is_called_says_how_it_is_observed() {
        for id in ["harness::on-session-finished", "harness::on-timer"] {
            assert!(agents_never_call(id), "{id}");
            let refused = never_called(id);
            assert!(refused.is_error);
            let message = refused.details["message"].as_str().unwrap();
            assert!(
                message.contains("harness::observe { \"function_id\""),
                "{message}"
            );
            assert!(!message.contains("not permitted"), "{message}");
        }
        let other = never_called("harness::on-turn-completed");
        assert!(
            other.details["message"]
                .as_str()
                .unwrap()
                .contains("not permitted")
        );
    }

    /// Prevents: an end in the wrong place that is dropped without a word, so that the
    /// observer never ends while the agent tells the user it does.
    #[test]
    fn a_field_nobody_reads_is_refused_and_told_where_it_belongs() {
        let refused = |field: &str, value: Value| {
            let mut call = json!({ "function_id": "email::on-new-mail", "once": false });
            call[field] = value;
            let agents = refuse_unknown(&req(call.clone()).unknown);
            call["session_id"] = json!("s");
            let direct: DirectObserveRequest = serde_json::from_value(call).unwrap();
            assert_eq!(direct.session_id.as_deref(), Some("s"));
            let direct = refuse_unknown(&direct.observe.unknown);
            assert_eq!(agents.is_err(), direct.is_err(), "{field}");
            agents.err().map(|e| e.to_string())
        };
        for end in ENDS {
            let why = refused(end, json!(319_284_000)).unwrap();
            assert!(why.contains(&format!("no field `{end}`")), "{why}");
            assert!(
                why.contains("nothing is observed")
                    && why.contains(r#""lifecycle": { "expires_in_ms""#),
                "{why}"
            );
        }
        let fires = refused("max_fires", json!(3)).unwrap();
        assert!(fires.contains(r#""lifecycle": { "max_fires""#), "{fires}");
        let other = refused("filter", json!({})).unwrap();
        assert!(
            other.contains("no field `filter`") && other.contains("filters"),
            "{other}"
        );
        // The engine's own, what only names the call, and the session an agent names.
        for free in ["_caller_worker_id", "description", "session_id"] {
            assert_eq!(refused(free, json!("x")), None, "{free}");
        }
        // Each field it has is read, and none of them lands there.
        let all = req(json!({
            "function_id": "email::on-new-mail", "namespace": "n", "args": {}, "filters": {},
            "label": "l", "action": "a", "rule": { "text": "t" }, "collect": true, "once": false,
            "target": { "function_id": "state::set" }, "conditions": [],
            "lifecycle": { "expires_in_ms": 60_000 },
        }));
        assert!(all.unknown.is_empty(), "{:?}", all.unknown);
        assert_eq!(all.lifecycle.unwrap().expires_in_ms, Some(60_000));
    }

    /// Prevents: "every" set up for five hundred events that ends at the first one.
    #[test]
    fn a_count_beside_once_is_refused() {
        let check = |more: Value| {
            let mut call = json!({ "function_id": STATE_ON_CHANGED_FN });
            for (name, value) in more.as_object().unwrap() {
                call[name] = value.clone();
            }
            let req = req(call);
            validate_count(&req, effective_once(&req)).map_err(|e| e.to_string())
        };
        let many = json!({ "max_fires": 500 });
        // Notify me is once unless it says otherwise.
        for once in [
            json!({ "lifecycle": many }),
            json!({ "lifecycle": many, "once": true }),
            json!({ "lifecycle": { "once": true, "max_fires": 500 } }),
        ] {
            let why = check(once).unwrap_err();
            assert!(
                why.contains("`once: false`") && why.contains("max_fires: 500"),
                "{why}"
            );
        }
        for fine in [
            json!({ "lifecycle": many, "once": false }),
            json!({ "lifecycle": many, "target": { "function_id": "state::set" } }),
            json!({ "lifecycle": { "max_fires": 1 } }),
            json!({ "lifecycle": many, "function_id": crate::timer::ON_TIMER_FN }),
            json!({}),
        ] {
            assert_eq!(check(fine.clone()), Ok(()), "{fine}");
        }
    }

    /// Prevents: an agent that worked an end out wrong and tells the user it is exact.
    #[test]
    fn the_answer_says_the_time_and_the_end() {
        let at = 1_798_791_360_000;
        let told = json!(ObserveResponse::new("sub_1".into(), false, Some(at), None));
        assert_eq!(told["ends_at"], "2027-01-01T08:16:00Z");
        assert_eq!(
            told["now"].as_str().unwrap().len(),
            "2027-01-01T08:16:00Z".len()
        );
        let endless = json!(ObserveResponse::new("sub_1".into(), false, None, None));
        assert_eq!(endless.get("ends_at"), None);
    }

    /// Prevents: a refusal for the name `harness::observe` itself gives the id.
    #[test]
    fn an_observer_is_removed_by_the_name_it_was_given() {
        for name in ["id", "observer_id"] {
            let named = json!({ (name): "sub_1" });
            let req: UnobserveRequest = serde_json::from_value(named.clone()).unwrap();
            assert_eq!(req.id, "sub_1");
            let req: DirectUnobserveRequest = serde_json::from_value(named).unwrap();
            assert_eq!(req.unobserve.id, "sub_1");
        }
    }

    #[test]
    fn lifecycle_deadlines_are_relative_only() {
        assert!(validate_lifecycle(None).is_ok());
        assert!(
            validate_lifecycle(Some(&LifecycleRequest {
                max_fires: Some(0),
                ..Default::default()
            }))
            .is_err()
        );
        for bad in [0_i64, -5] {
            let err = validate_lifecycle(Some(&LifecycleRequest {
                expires_in_ms: Some(bad),
                ..Default::default()
            }))
            .unwrap_err()
            .to_string();
            assert!(err.contains("must be positive"), "got: {err}");
        }
        assert!(
            validate_lifecycle(Some(&LifecycleRequest {
                max_fires: Some(1),
                expires_in_ms: Some(60_000),
                ..Default::default()
            }))
            .is_ok()
        );

        // Relative resolves against the observe clock.
        let lifecycle = LifecycleRequest {
            expires_in_ms: Some(60_000),
            ..Default::default()
        };
        assert_eq!(resolved_expires_at(Some(&lifecycle), 1_000), Some(61_000));
        assert_eq!(resolved_expires_at(None, 1_000), None);
        assert_eq!(
            resolved_expires_at(Some(&LifecycleRequest::default()), 1_000),
            None
        );
    }

    /// The retired absolute form must be a NAMED error, not a silently
    /// dropped deadline: models carried `expires_at` over from old contracts
    /// and every observed value was a stale epoch guess.
    #[test]
    fn absolute_expires_at_is_rejected_by_name() {
        let err = serde_json::from_value::<LifecycleRequest>(json!({
            "once": true,
            "expires_at": 1_770_000_000_000_i64
        }))
        .unwrap_err()
        .to_string();
        assert!(err.contains("expires_at"), "got: {err}");
        assert!(err.contains("expires_in_ms"), "got: {err}");
    }

    #[test]
    fn an_expired_reservation_is_not_reported_as_capacity() {
        assert!(require_reserved(ReserveOutcome::Reserved).is_ok());
        let full = require_reserved(ReserveOutcome::Capacity)
            .unwrap_err()
            .to_string();
        assert!(full.contains("observer cap reached"));

        let expired = require_reserved(ReserveOutcome::Exhausted)
            .unwrap_err()
            .to_string();
        assert!(expired.contains("lifecycle expired"));
        assert!(!expired.contains("cap reached"));
    }

    #[test]
    fn in_turn_observer_calls_are_forced_to_the_calling_session() {
        // Absent, null, and forged explicit ids all take the caller.
        let filled = |id: &str, args: Value| with_caller_session_id(id, &args, "s_me");
        let links = crate::linked_items::LINKS_ID;
        for args in [
            json!({}),
            json!({ "session_id": null }),
            json!({ "session_id": "s_other" }),
        ] {
            assert_eq!(
                filled(links, args).unwrap(),
                json!({ "session_id": "s_me" })
            );
        }
        let link = json!({ "items": [], "source": "manual" });
        let linked = filled(crate::linked_items::LINK_ID, link).unwrap();
        assert_eq!(linked["source"], "agent");
        // An array would be read field by field: its session must not pass.
        for shapeless in [json!("nope"), json!(null), json!(["s_other", []])] {
            let refused = with_job_owner(&shapeless, "s_me", None).unwrap_err();
            assert_eq!(refused.code(), "harness/invalid_request");
            let refused = filled(links, shapeless).unwrap_err();
            assert_eq!(refused.code(), "harness/invalid_request");
        }
    }

    #[test]
    fn trusted_self_send_is_intercepted_locally() {
        let arguments = json!({ "session_id": "s", "message": "hello" });
        let request = send_invocation_context(crate::functions::SEND_ID, &arguments, "s", true)
            .expect("trusted self-send should be intercepted");
        assert_eq!(request.session_id.as_deref(), Some("s"));
    }

    #[test]
    fn sends_without_trusted_exact_self_target_use_engine_dispatch() {
        let cases = [
            json!({ "session_id": "other", "message": "hello" }),
            json!({ "message": "hello" }),
            json!({ "session_id": 42, "message": "hello" }),
            json!({ "session_id": "s", "message": 42 }),
        ];
        for arguments in cases {
            assert!(
                send_invocation_context(crate::functions::SEND_ID, &arguments, "s", true,)
                    .is_none()
            );
        }

        let self_send = json!({ "session_id": "s", "message": "hello" });
        assert!(
            send_invocation_context(crate::functions::SEND_ID, &self_send, "s", false,).is_none()
        );
        assert!(send_invocation_context("state::get", &self_send, "s", true).is_none());
    }

    /// The intercepted controls are published by the harness itself for
    /// native exposure — but only when the turn's policy allows them.
    #[test]
    fn native_observe_controls_follow_dispatch_policy() {
        let both = policy_allowing(&[OBSERVE_ID, UNOBSERVE_ID]);
        let tools = native_control_tools(&both);
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, [OBSERVE_ID, UNOBSERVE_ID]);
        assert!(
            tools
                .iter()
                .all(|t| t.execution_mode.as_deref() == Some("sequential"))
        );

        let observe_only = policy_allowing(&[OBSERVE_ID]);
        let names: Vec<String> = native_control_tools(&observe_only)
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(names, [OBSERVE_ID]);

        let mut walled = policy_allowing(&["*"]);
        assert!(native_control_tools(&walled).len() == 2);
        // Under the leaf wall the toolset keeps observe and loses unobserve:
        // a leaf observes for itself but cannot retract anyone's observer, which
        // is why its observer must be self-limiting (MOT-4766).
        walled = CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
            allow: vec!["*".into()],
            deny: crate::policy::CONTROL_PLANE_DENY
                .iter()
                .map(|s| s.to_string())
                .collect(),
            expose: Default::default(),
            ..Default::default()
        }));
        let names: Vec<String> = native_control_tools(&walled)
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert_eq!(names, [OBSERVE_ID]);
    }

    fn leaf_policy() -> CompiledPolicy {
        CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
            allow: vec!["*".into()],
            deny: crate::policy::CONTROL_PLANE_DENY
                .iter()
                .map(|s| s.to_string())
                .collect(),
            expose: Default::default(),
            ..Default::default()
        }))
    }

    // The half a leaf keeps: park on your own work instead of polling for it.
    #[test]
    fn a_leaf_may_observe_for_itself() {
        assert!(reject_leaf_control_plane(&leaf_policy(), true, None).is_ok());
    }

    // A root under a narrow allow-list cannot spawn either, and reading that
    // as leafness refused its mechanical-call bindings — which is how this
    // change first broke INT-016's standing observer.
    #[test]
    fn a_parentless_session_keeps_both_shapes_however_narrow_its_policy() {
        let narrow = leaf_policy();
        assert!(reject_leaf_control_plane(&narrow, false, Some("database::execute")).is_ok());
        assert!(reject_leaf_control_plane(&narrow, false, None).is_ok());
        // ...and its standing observer keeps the open end it asked for.
        assert_eq!(
            leaf_observer_deadline(&narrow, false, None, 1_000, 1_800_000),
            None
        );
    }

    // The half it does not: durable machinery pointed at someone else's
    // function, which it could not remove afterwards.
    #[test]
    fn a_leaf_may_not_bind_a_mechanical_call() {
        let err = reject_leaf_control_plane(&leaf_policy(), true, Some("database::execute"))
            .expect_err("a mechanical call is control plane");
        let text = format!("{err:?}");
        assert!(text.contains("database::execute"), "{text}");
        assert!(text.contains("Omit `target`"), "{text}");
        // A root (or an explicit orchestrator child) keeps both shapes.
        assert!(
            reject_leaf_control_plane(&policy_allowing(&["*"]), true, Some("database::execute"))
                .is_ok()
        );
    }

    // Which statuses mean "nothing left to wait for". Getting this wrong in
    // either direction is silent: too narrow and the observer still strands, too
    // wide and a live operation's observer is refused. An unknown status must read
    // as in-flight (MOT-4766).
    #[test]
    fn only_the_three_terminal_operation_statuses_are_settled() {
        for status in ["succeeded", "failed", "cancelled"] {
            assert!(is_settled_operation(status), "{status} is terminal");
        }
        for status in ["running", "", "queued", "Succeeded", "partial"] {
            assert!(!is_settled_operation(status), "{status} is still in flight");
        }
    }

    /// The settled-operation preflight reads the operation from the Compose
    /// progress observer's `input.operation_id` filter, and only there.
    #[test]
    fn the_compose_preflight_reads_the_operation_filter() {
        let watch = req(json!({
            "function_id": COMPOSE_PROGRESS_FN,
            "filters": {
                "input.operation_id": { "$eq": "compose:op-1" },
                "input.terminal": { "$eq": true },
            }
        }));
        assert_eq!(compose_operation_id(&watch), Some("compose:op-1"));
        assert_eq!(
            compose_operation_id(&req(json!({ "function_id": COMPOSE_PROGRESS_FN }))),
            None
        );
        assert_eq!(
            compose_operation_id(&req(state(Some("compose:op-1"), None))),
            None
        );
    }

    // `once: true` caps deliveries, not time: the run-30 hang was two `once`
    // Compose observers that never fired, on a child that cannot unobserve. Every
    // leaf observer gets a deadline whether it asked or not.
    #[test]
    fn a_leaf_observer_always_carries_a_deadline() {
        let leaf = leaf_policy();
        let now = 1_000_000;
        let cap = now + 1_800_000;

        assert_eq!(
            leaf_observer_deadline(&leaf, true, None, now, 1_800_000),
            Some(cap)
        );
        // A shorter request is honoured; a longer one is capped.
        assert_eq!(
            leaf_observer_deadline(&leaf, true, Some(now + 5_000), now, 1_800_000),
            Some(now + 5_000)
        );
        assert_eq!(
            leaf_observer_deadline(&leaf, true, Some(now + 9_000_000), now, 1_800_000),
            Some(cap)
        );
        // A root is left exactly as it asked, open-ended included.
        let root = policy_allowing(&["*"]);
        assert_eq!(
            leaf_observer_deadline(&root, true, None, now, 1_800_000),
            None
        );
        assert_eq!(
            leaf_observer_deadline(&root, true, Some(now + 9_000_000), now, 1_800_000),
            Some(now + 9_000_000)
        );
    }

    #[test]
    fn observe_control_tool_contract_has_compact_return_guidance() {
        let (description, _) = control_contract(OBSERVE_ID)
            .expect("harness::observe should expose a public control contract");
        assert_eq!(description, OBSERVE_TOOL_DESC);
        assert!(description.contains("Returns `{ observer_id, once }`"));
        assert!(description.contains("Call-target results are discarded"));

        let tool = native_control_tools(&policy_allowing(&[OBSERVE_ID]))
            .into_iter()
            .next()
            .expect("harness::observe should be present on the native control surface");
        assert_eq!(tool.name, OBSERVE_ID);
        assert_eq!(tool.description, OBSERVE_TOOL_DESC);
    }

    fn policy_allowing(allow: &[&str]) -> CompiledPolicy {
        CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
            allow: allow.iter().map(|s| s.to_string()).collect(),
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        }))
    }

    const AGENT_FORBIDDEN_CALLS: &[&str] = &[
        "harness::ask::answer",
        "harness::ask::settle",
        "kanban::question::answer",
        "harness::state::get",
        "harness::state::list",
        "harness::state::compare-and-set",
        "state::claim-namespace",
        "engine::observers::dispose",
        "mcp-server::handler",
        "laptop::mcp-server::handler",
        "gantry::middleware",
        "laptop::gantry::middleware",
        "harness::child-report",
        crate::chat_key::REGISTER_ID,
        crate::chat_key::REVOKE_ID,
        crate::chat_key::CHECK_ID,
        crate::functions::outside::CALL_ID,
        crate::functions::outside::JUDGE_ID,
        crate::functions::outside::ASKED_ID,
        crate::functions::outside::ANSWER_ID,
        crate::functions::outside::feed::FEED_ID,
        crate::functions::outside::feed::ON_EVENT_ID,
        "widget::call",
        "widget::feed",
        "cockpit::widgets::open",
        "cockpit::widgets::kept",
        "cockpit::widgets::report",
        "cockpit::widgets::on-event",
        "cockpit::widgets::on-conversation-deleted",
        "provider::openai-codex::login::start",
        "provider::openai-codex::login::poll",
        "provider::openai-codex::login::cancel",
        "provider::openai-codex::auth::status",
        "provider::openai-codex::auth::logout",
        "provider-openai-codex::state::get",
        "provider-openai-codex::state::list",
        "provider-openai-codex::state::compare-and-set",
        "provider::openai-codex::login::future-operation",
        "provider::openai-codex::auth::future-operation",
        // Re-entering the pipeline for the caller's own session would wait on
        // the session lock the running step holds across function execution.
        crate::functions::FUNCTION_CALL_ID,
        crate::functions::FUNCTION_RESOLVE_ID,
        "provider-openai-codex::state::future-operation",
        // Any worker's private state, one that is not written yet too.
        "cron::state::get",
        "cron::state::list",
        "cron::state::compare-and-set",
        "security-scan::state::compare-and-set",
        "cockpit::state::compare-and-set",
        "home::state::compare-and-set",
        "other-worker::state::get",
        // Its payload names a binding: a direct call would deliver into it.
        crate::functions::observer_deliver::DELIVER_ID,
        // Operator-only: approving an entry lets the worker run a command or
        // send a stored secret, and a sign-in mints a credential.
        "mcp-client::servers::approve",
        "mcp-client::login::start",
        // Console controls that take any session's id.
        crate::functions::UNQUEUE_ID,
        crate::functions::EDIT_QUEUED_ID,
        crate::functions::MOVE_QUEUED_ID,
        crate::functions::TEARDOWN_ID,
        crate::accounts::RETRY_ID,
        // Another harness's turn controls, and the calls its worker makes
        // back: an agent must not drive an agent that runs with its own
        // permissions. The probe and the session preview start processes.
        "acp-x::harness::turn",
        "claude::harness::cancel",
        "a::harness::answer",
        "acp-x::harness::steer",
        // Another harness's background shells and monitors (H26).
        "claude-code::background::stop",
        "acp-x::background::read",
        // And this one's own, with the shell's behind them (chat-activity D8).
        crate::background::LIST_ID,
        crate::background::READ_ID,
        crate::background::STOP_ID,
        crate::background::ON_CHANGED_ID,
        "shell::background::list",
        "shell::background::read",
        "shell::background::stop",
        "shell::background::on-changed",
        crate::functions::stop::KILL_SESSION_JOBS,
        "laptop::shell::kill-session-jobs",
        crate::functions::ext_turn::REPORT_ID,
        crate::functions::ext_turn::ASK_OPEN_ID,
        crate::functions::agent_named::ID,
        crate::titles::regenerate::ID,
        // Only the worker an answer went to reports its relay; the Needs-you
        // index and its approval target are the person's (permission-requests).
        crate::ask_store::RELAY_ID,
        crate::needs_you::LIST_ID,
        crate::needs_you::approvals::ON_APPROVAL_ID,
        "acp-client::agents::probe",
        "acp-client::sessions::preview",
        "claude-code::sessions::list",
        "claude-code::on-session-deleted",
        "provider::claude-code::install",
        "provider::claude-code::install::status",
        // A foreign harness's release, adopt and session list, moving a chat,
        // and its hand-off text (refused as a prefix) are the person's and the
        // agent worker's.
        "claude::harness::release",
        "claude::harness::adopt",
        "acp-x::harness::sessions",
        "harness::switch",
        "harness::handoff::render",
        "harness::handoff::later",
        // They reach a foreign harness's adopt one hop later.
        "ade::conversations::import",
        "ade::conversations::attach",
    ];

    pub(crate) fn disconnected_deps() -> Deps {
        let iii = std::sync::Arc::new(iii_sdk::IIIClient::new("ws://127.0.0.1:0"));
        Deps::new(
            iii.clone(),
            std::sync::Arc::new(tokio::sync::RwLock::new(std::sync::Arc::new(
                crate::config::WorkerConfig::default(),
            ))),
            crate::discovery::new_cell(),
            crate::skills::new_cell(),
            crate::events::TurnEvents::register(&iii),
            crate::hooks::HookRegistry::register(&iii),
        )
    }

    /// A harness event's handler trusts its input: a direct agent call would
    /// forge it for every session (a forged timer fires their observers, a forged
    /// session deletion drops another session's bindings).
    #[tokio::test]
    async fn harness_events_are_never_called_directly() {
        let deps = disconnected_deps();
        let engine = deps.engine().await;
        let policy = policy_allowing(&["*"]);
        for id in [
            crate::timer::ON_TIMER_FN,
            "harness::on-turn-completed",
            "harness::on-session-deleted",
            "harness::on-session-tree-deletion",
            "harness::hook::on-post-turn",
            "harness::projects::on-changed",
            "harness::on-engine-change",
            "harness::on-compose-operation",
            "harness::on-config-change",
        ] {
            let result = tokio::time::timeout(
                std::time::Duration::from_millis(100),
                invoke(
                    &deps,
                    &engine,
                    &policy,
                    id,
                    None,
                    &json!({ "scheduled_at": 1 }),
                    "owner",
                    false,
                    None,
                ),
            )
            .await
            .unwrap_or_else(|_| panic!("{id} escaped the agent guard"));
            assert!(result.is_error, "{id} must be denied");
            assert_eq!(result.details["error"], "policy_denied", "{id}");
        }
        // Not every id with an `on-` in it is an event.
        assert!(!is_harness_event("harness::delete-session-tree"));
        assert!(!is_harness_event("shell::on-job-finished"));
        // Observing the timer stays allowed: the guard is on calls only.
        assert!(!agent_call_forbidden(crate::timer::ON_TIMER_FN));
    }

    /// code-runner has a list of its own, for scripts, and its test reads this file: a name
    /// that is added only here turns that one red.
    #[test]
    fn what_agents_never_call_is_written_down() {
        let catalog = crate::surface::catalog().into_iter();
        let ids: std::collections::BTreeSet<&str> = catalog
            .map(|spec| spec.function_id)
            .filter(|id| agents_never_call(id))
            .chain(AGENT_FORBIDDEN_CALLS.iter().copied())
            .collect();
        let now: String = ids.into_iter().map(|id| format!("{id}\n")).collect();
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/golden/agents-never-call.txt"
        );
        if std::env::var("UPDATE_GOLDENS").is_ok_and(|update| update == "1") {
            std::fs::write(file, &now).unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(file).unwrap_or_default(),
            now,
            "UPDATE_GOLDENS=1 cargo test writes {file}; a new name belongs in \
             code-runner/src/agent_dispatch.rs too"
        );
    }

    #[tokio::test]
    async fn operator_only_calls_are_denied_before_dispatch_even_with_allow_all() {
        let deps = disconnected_deps();
        let engine = deps.engine().await;
        let policy = policy_allowing(&["*"]);
        for &id in AGENT_FORBIDDEN_CALLS {
            assert!(
                policy.allows(id),
                "the policy must allow {id} for this regression"
            );
            // No connected engine: a denial must complete locally, without
            // waiting for an RPC timeout or relying on the target's own auth.
            let result = tokio::time::timeout(
                std::time::Duration::from_millis(100),
                invoke(
                    &deps,
                    &engine,
                    &policy,
                    id,
                    None,
                    &json!({}),
                    "owner",
                    false,
                    None,
                ),
            )
            .await
            .unwrap_or_else(|_| panic!("{id} escaped the agent guard"));
            assert!(result.is_error, "{id} must be denied");
            assert_eq!(result.details["error"], "policy_denied", "{id}");
            assert_eq!(result.details["function_id"], id);

            // Nor observed: an observer would read every call of it.
            let observed = tokio::time::timeout(
                std::time::Duration::from_millis(100),
                invoke(
                    &deps,
                    &engine,
                    &policy,
                    OBSERVE_ID,
                    None,
                    &json!({ "function_id": id }),
                    "owner",
                    false,
                    None,
                ),
            )
            .await
            .unwrap_or_else(|_| panic!("observing {id} escaped the agent guard"));
            let error = observed.details["error"].as_str().unwrap_or_default();
            assert!(
                error.contains("not available to agents")
                    || error.contains("cannot observe harness function"),
                "{id} must not be observable by agents: {error}"
            );
        }
    }

    /// A control this harness answers itself is answered only in its own
    /// namespace. Named in another, it is refused: dispatching it would reach
    /// that namespace's harness without this one's guards.
    #[tokio::test]
    async fn a_harness_control_named_in_another_namespace_is_refused() {
        let deps = disconnected_deps();
        let engine = deps.engine().await;
        let policy = policy_allowing(&["*"]);
        let wait = std::time::Duration::from_millis(100);
        let observe = json!({ "function_id": AGENT_FORBIDDEN_CALLS[0] });
        let implicit = crate::clients::engine::resolve_namespace(OBSERVE_ID, None);
        let local = |r: &ResultData| {
            let e = r.details["error"].as_str().unwrap_or_default();
            e.contains("not available to agents") || e.contains("cannot observe harness function")
        };
        for here in [None, Some(implicit.as_str())] {
            let result = tokio::time::timeout(
                wait,
                invoke(
                    &deps, &engine, &policy, OBSERVE_ID, here, &observe, "owner", false, None,
                ),
            )
            .await;
            assert!(local(&result.expect("the own copy answers locally")));
        }
        let refusal = |id: &str| {
            format!(
                "harness controls run only in this harness's namespace ({implicit}); \
                 {id} was called in namespace zz-a"
            )
        };
        let self_send = json!({ "session_id": "owner", "message": "hi" });
        let other_send = json!({ "session_id": "s2", "message": "hi" });
        for (id, args) in [
            (OBSERVE_ID, &observe),
            (UNOBSERVE_ID, &observe),
            (crate::functions::SEND_ID, &self_send),
            (crate::functions::SEND_ID, &other_send),
            (crate::functions::SPAWN_ID, &observe),
            (crate::functions::ASK_ID, &observe),
            (crate::todo::TODO_ID, &observe),
        ] {
            // No engine is connected: a dispatched call would wait or fail in transport.
            let result = tokio::time::timeout(
                wait,
                invoke(
                    &deps,
                    &engine,
                    &policy,
                    id,
                    Some("zz-a"),
                    args,
                    "owner",
                    true,
                    None,
                ),
            )
            .await
            .unwrap_or_else(|_| panic!("{id} in zz-a was dispatched"));
            assert_eq!(result.details["error"], refusal(id));
        }
        // Any other harness function is an ordinary call there.
        for (id, args) in [("harness::status", &observe)] {
            let result = tokio::time::timeout(
                wait,
                invoke(
                    &deps,
                    &engine,
                    &policy,
                    id,
                    Some("zz-a"),
                    args,
                    "owner",
                    true,
                    None,
                ),
            )
            .await;
            assert!(
                result.map_or(true, |r| r.details["error"] != refusal(id)),
                "{id} was refused"
            );
        }
    }

    #[test]
    fn todo_is_a_harness_control() {
        assert!(is_harness_control("harness::todo"));
    }

    #[test]
    fn agents_cannot_call_foreign_harness_controls() {
        for id in [
            "acp-x::harness::turn",
            "claude::harness::cancel",
            "a::harness::answer",
            "acp-x::harness::steer",
            "claude-code::harness::steer",
            "claude-code::background::list",
            "claude-code::background::read",
            "claude-code::background::stop",
            "claude-code::background::on-changed",
            "acp-x::background::list",
            "acp-x::background::stop",
            "iii::background::on-changed",
            "shell::background::list",
            "shell::background::on-changed",
            "harness::background::on-job-changed",
            "harness::turn::report",
            "harness::ask::open",
            "harness::agent-named",
            "harness::context-widgets",
            "acp-client::agents::probe",
            "acp-client::sessions::preview",
            "claude-code::sessions::list",
            "claude-code::on-session-deleted",
            "claude::harness::release",
            "claude::harness::adopt",
            "acp-x::harness::sessions",
            "session::set-harness",
            "voice::talk::options",
            "voice::talk::start",
            "voice::talk::push",
            "approval::let-through",
            "approval::set-mode",
            "harness::usage-limits::carry-on",
            "harness::usage-limits::list",
            "harness::usage-limits::check",
        ] {
            assert!(agent_call_forbidden(id), "{id} must be forbidden");
        }
        assert!(is_foreign_harness_control("claude::harness::release"));
        assert!(is_foreign_harness_control("claude::harness::adopt"));
        assert!(is_foreign_harness_control("acp-x::harness::sessions"));
        assert!(is_foreign_harness_control("acp-x::harness::steer"));
        assert!(is_foreign_harness_control("acp-x::background::stop"));
        assert!(is_foreign_harness_control("acp-x::background::on-changed"));
        for id in [
            "acp-x::harness::options::get",
            "acp-x::harness::options::set",
            "acp-x::harness::options::reset",
            "acp-x::harness::options::on-changed",
        ] {
            assert!(
                is_foreign_harness_control(id),
                "{id} must be a foreign control"
            );
            assert!(agent_call_forbidden(id), "{id} must be forbidden");
        }
        assert!(!is_foreign_harness_control("my::options::get"));
        // This harness's own turn step is not another harness's control.
        assert!(!is_foreign_harness_control("harness::turn"));
        assert!(!agent_call_forbidden("harness::turn"));
    }

    #[test]
    fn an_agent_send_to_a_foreign_harness_is_refused() {
        for (requested, stored) in [(Some("acp-x"), None), (None, Some("acp-x"))] {
            let refusal = agent_send_refusal_for(requested, stored)
                .unwrap_or_else(|| panic!("{requested:?}/{stored:?} must be refused"));
            assert!(refusal.contains("acp-x"), "{refusal}");
        }
        for (requested, stored) in [(Some("iii"), Some("iii")), (None, None)] {
            assert_eq!(agent_send_refusal_for(requested, stored), None);
        }
    }

    #[tokio::test]
    async fn invoke_refuses_an_agent_send_naming_a_foreign_harness() {
        let deps = disconnected_deps();
        let engine = deps.engine().await;
        let policy = policy_allowing(&["*"]);
        let args = json!({ "session_id": "s2", "message": "hi", "harness": "acp-x" });
        // No engine is connected: a refusal must not wait on a read or a dispatch.
        let result = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            invoke(
                &deps,
                &engine,
                &policy,
                crate::functions::SEND_ID,
                None,
                &args,
                "owner",
                false,
                None,
            ),
        )
        .await
        .expect("the send was dispatched");
        assert!(result.is_error);
        assert_eq!(result.details["error"]["code"], "agent_send_unsupported");
    }

    /// The last place every call of an agent goes through: also one that was
    /// let go after a card, or changed by a hook.
    #[tokio::test]
    async fn invoke_refuses_what_only_a_person_changes() {
        let deps = disconnected_deps();
        let engine = deps.engine().await;
        let policy = policy_allowing(&["*"]);
        let gate = json!({ "id": "default-approval-gate", "value": {} });
        let scope = json!({ "scope": "harness_turn", "key": "s2", "value": {} });
        for (id, args) in [
            ("harness::projects::create", json!({ "name": "x" })),
            ("harness::chat-settings::set", json!({ "yolo": true })),
            ("harness::filesystem::grant", json!({ "root": "/" })),
            ("configuration::set", gate),
            ("state::set", scope.clone()),
            (
                "fp::pipe",
                json!({ "through": [{ "function": "state::set", "payload": scope }] }),
            ),
            ("configuration::set", json!(["default-approval-gate", {}])),
            ("session::set-meta", json!({ "session_id": "s2" })),
            ("harness::compact", json!({ "session_id": "s2" })),
            ("harness::side-chat::close", json!({ "session_id": "s2" })),
            ("harness::filesystem::revoke", json!({ "root": "/" })),
            (
                "harness::send",
                json!({ "session_id": "s2", "message": "/compact" }),
            ),
        ] {
            for namespace in [None, Some("other")] {
                // No engine is connected: a refusal must not wait on a dispatch.
                let call = invoke(
                    &deps, &engine, &policy, id, namespace, &args, "owner", false, None,
                );
                let result = tokio::time::timeout(std::time::Duration::from_millis(100), call);
                let result = result.await.unwrap_or_else(|_| panic!("{id} was called"));
                assert!(result.is_error, "{id}");
                assert_eq!(result.details["error"], "policy_denied", "{id}");
                assert_eq!(result.details["function_id"], id);
            }
        }
    }

    #[test]
    fn what_only_a_person_changes_is_no_binding_target() {
        let policy = policy_allowing(&["*"]);
        for id in ["session::append", "laptop::session::append"] {
            let reason = validate_call_target(id, &policy).unwrap_err();
            assert!(reason.contains("only a person"), "{id}: {reason}");
        }
        for id in [
            "session::get",
            "session::archive",
            "state::set",
            "configuration::set",
            "coder::create-file",
            "fp::pipe",
            "devin::session::create",
        ] {
            assert_eq!(validate_call_target(id, &policy), Ok(()), "{id}");
        }
    }

    /// The agent reads why at once, not from each fire that fails.
    #[tokio::test]
    async fn a_target_whose_payload_holds_a_persons_call_is_refused_when_it_is_made() {
        let deps = disconnected_deps();
        let policy = policy_allowing(&["*"]);
        for (id, refused) in [("session::append", true), ("session::get", false)] {
            let calls = json!([{ "function": id, "payload": { "session_id": "s2" } }]);
            let r = req(json!({
                "function_id": STATE_ON_CHANGED_FN,
                "target": { "function_id": "fp::batch", "payload": { "calls": calls } }
            }));
            // What is not refused waits for the approval-gate's answer.
            let result = tokio::time::timeout(
                std::time::Duration::from_millis(100),
                resolve_target(&deps, &r, "owner", &policy),
            )
            .await;
            let reason = match result {
                Ok(Err(HarnessError::InvalidRequest(reason))) => reason,
                _ => String::new(),
            };
            assert_eq!(reason.contains("only a person"), refused, "{id}: {reason}");
        }
    }

    /// What is only asked about never runs from an observer, so the agent reads that when
    /// it makes one, and not never.
    #[tokio::test]
    async fn a_target_that_would_be_asked_about_is_refused_when_it_is_made() {
        let deps = disconnected_deps();
        let policy =
            |lists: Value| CompiledPolicy::from(Some(&serde_json::from_value(lists).unwrap()));
        let pipe = json!({ "through": [{ "function": "shop::refund", "payload": {} }] });
        let shell = json!({ "command": "iii call shop::refund" });
        for (target, payload) in [("fp::pipe", &pipe), ("shell::exec", &shell)] {
            for (lists, refused) in [
                (json!({ "allow": [target], "ask": ["*"] }), true),
                (
                    json!({ "allow": [target, "shop::refund"], "ask": ["*"] }),
                    false,
                ),
                (json!({ "allow": ["*"] }), false),
            ] {
                let r = req(json!({
                    "function_id": STATE_ON_CHANGED_FN,
                    "target": { "function_id": target, "payload": payload }
                }));
                let policy = policy(lists.clone());
                // What is not refused waits for the approval-gate's answer.
                let result = tokio::time::timeout(
                    std::time::Duration::from_millis(100),
                    resolve_target(&deps, &r, "owner", &policy),
                )
                .await;
                let reason = match result {
                    Ok(Err(HarnessError::InvalidRequest(reason))) => reason,
                    _ => String::new(),
                };
                let said = reason.contains("`shop::refund` does not run by itself")
                    && reason.contains("Call it yourself on a turn");
                assert_eq!(said, refused, "{target} {lists}: {reason}");
            }
        }
    }

    /// What the queue would call is the conversation's to call, or it isn't queued.
    #[tokio::test]
    async fn a_target_that_queues_what_the_policy_refuses_is_refused_when_it_is_made() {
        let deps = disconnected_deps();
        let policy = policy_allowing(&["queue::enqueue", "shop::ship", "harness::*"]);
        for (id, refused) in [
            ("shop::refund", Some("is not allowed in")),
            ("shop::ship", None),
            // Its own to call, but not a queue's.
            (
                "harness::spawn",
                Some("call it from a turn, not from a queue"),
            ),
        ] {
            let r = req(json!({
                "function_id": STATE_ON_CHANGED_FN,
                "target": { "function_id": "queue::enqueue",
                    "payload": { "queue": "later", "function_id": id, "data": {} } }
            }));
            let result = tokio::time::timeout(
                std::time::Duration::from_millis(100),
                resolve_target(&deps, &r, "owner", &policy),
            )
            .await;
            match (refused, result) {
                (Some(why), Ok(Err(HarnessError::InvalidRequest(reason)))) => {
                    assert!(reason.contains(why), "{id}: {reason}")
                }
                // Nothing here answers for the approval-gate: only what the policy
                // lets through is still waiting for it.
                (None, Err(_waits)) => {}
                (_, Ok(Ok(_))) => panic!("{id}: made without the approval-gate's answer"),
                (_, Ok(Err(reason))) => panic!("{id}: {reason}"),
                (Some(_), Err(_waits)) => panic!("{id}: went past the policy"),
            }
        }
    }

    #[test]
    fn operator_only_calls_cannot_be_binding_targets_even_with_allow_all() {
        let policy = policy_allowing(&["*"]);
        for &id in AGENT_FORBIDDEN_CALLS {
            assert!(policy.allows(id));
            assert!(
                validate_call_target(id, &policy).is_err(),
                "{id} must be denied"
            );
        }
    }

    /// A person's own worker may have a name that ends like another's.
    #[test]
    fn a_worker_whose_name_only_ends_like_mcp_servers_is_an_ordinary_one() {
        for id in [
            "acme-mcp-server::handler",
            "laptop::acme-mcp-server::handler",
            "acme-gantry::middleware",
            // An agent may ask for it.
            "gantry::verify",
        ] {
            assert!(!agents_never_call(id), "{id}");
            assert_eq!(validate_call_target(id, &policy_allowing(&["*"])), Ok(()));
        }
    }

    #[test]
    fn intercepted_observe_controls_cannot_be_binding_targets_even_with_allow_all() {
        let policy = policy_allowing(&["*"]);
        for id in [OBSERVE_ID, UNOBSERVE_ID] {
            assert!(policy.allows(id));
            assert!(
                validate_call_target(id, &policy).is_err(),
                "{id} must be intercepted"
            );
        }
    }

    #[tokio::test]
    async fn operator_only_observer_targets_and_conditions_are_denied() {
        let deps = disconnected_deps();
        let policy = policy_allowing(&["*"]);
        for id in AGENT_FORBIDDEN_CALLS
            .iter()
            .copied()
            .chain([OBSERVE_ID, UNOBSERVE_ID])
        {
            let r = req(json!({
                "function_id": STATE_ON_CHANGED_FN,
                "target": { "function_id": id }
            }));
            let result = tokio::time::timeout(
                std::time::Duration::from_millis(100),
                resolve_target(&deps, &r, "owner", &policy),
            )
            .await
            .unwrap_or_else(|_| panic!("{id} reached the approval probe"));
            assert!(
                matches!(result, Err(HarnessError::InvalidRequest(_))),
                "{id}"
            );
            let conditions = vec![ConditionSpec {
                function_id: id.into(),
                config: None,
            }];
            let result = tokio::time::timeout(
                std::time::Duration::from_millis(100),
                authorize_conditions(&deps, &conditions, "owner", &policy),
            )
            .await
            .unwrap_or_else(|_| panic!("{id} reached the condition approval probe"));
            assert!(
                matches!(result, Err(HarnessError::InvalidRequest(_))),
                "{id}"
            );
        }
    }

    #[tokio::test]
    async fn operator_only_post_turn_validators_are_denied_by_the_observe_intercept() {
        let deps = disconnected_deps();
        let engine = deps.engine().await;
        let policy = policy_allowing(&["*"]);
        for id in AGENT_FORBIDDEN_CALLS
            .iter()
            .copied()
            .chain([OBSERVE_ID, UNOBSERVE_ID])
        {
            let result = invoke(
                &deps,
                &engine,
                &policy,
                OBSERVE_ID,
                None,
                &json!({
                    "function_id": crate::hooks::ON_POST_TURN_FN,
                    "target": { "function_id": id }
                }),
                "owner",
                false,
                None,
            )
            .await;
            assert!(result.is_error, "{id} must not become a validator");
            assert!(result.details["error"].as_str().unwrap().contains(id));
        }
    }

    /// No agent observes a provider, even under `allow: ["*"]`: the router
    /// relays every session's model call to it unstamped.
    #[tokio::test]
    async fn a_provider_is_never_observed() {
        let deps = disconnected_deps();
        let engine = deps.engine().await;
        for id in ["provider::anthropic::stream", "provider::openai::embed"] {
            let result = tokio::time::timeout(
                std::time::Duration::from_millis(100),
                invoke(
                    &deps,
                    &engine,
                    &policy_allowing(&["*"]),
                    OBSERVE_ID,
                    None,
                    &json!({ "function_id": id }),
                    "owner",
                    false,
                    None,
                ),
            )
            .await
            .expect("the refusal completes locally");
            assert!(result.is_error);
            let error = result.details["error"].as_str().unwrap();
            assert!(error.contains("not observable"), "{error}");
        }
    }

    /// An agent observes only functions its policy allows: an observer reads
    /// the calls of its source.
    #[tokio::test]
    async fn an_observed_function_must_be_allowed_by_the_policy() {
        let deps = disconnected_deps();
        let engine = deps.engine().await;
        let result = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            invoke(
                &deps,
                &engine,
                &policy_allowing(&[OBSERVE_ID]),
                OBSERVE_ID,
                None,
                &json!({ "function_id": "router::provider::stream" }),
                "owner",
                false,
                None,
            ),
        )
        .await
        .expect("the refusal completes locally");
        assert!(result.is_error);
        let error = result.details["error"].as_str().unwrap();
        assert!(error.contains("dispatch policy"), "{error}");
        assert!(error.contains("router::provider::stream"), "{error}");
    }

    /// A deny in the old mesh spelling or the `<namespace>/` form still
    /// refuses observing that function in the namespace the agent names.
    #[tokio::test]
    async fn a_namespace_deny_refuses_observing_there() {
        let deps = disconnected_deps();
        let engine = deps.engine().await;
        for deny in ["laptop::shell::exec", "*::shell::*", "laptop/shell::exec"] {
            let policy = CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["*".to_string()],
                deny: vec![deny.to_string()],
                expose: Default::default(),
                ..Default::default()
            }));
            let result = tokio::time::timeout(
                std::time::Duration::from_millis(100),
                invoke(
                    &deps,
                    &engine,
                    &policy,
                    OBSERVE_ID,
                    None,
                    &json!({ "function_id": "shell::exec", "namespace": "laptop" }),
                    "owner",
                    false,
                    None,
                ),
            )
            .await
            .expect("the refusal completes locally");
            assert!(result.is_error, "{deny}");
            let error = result.details["error"].as_str().unwrap();
            assert!(error.contains("dispatch policy"), "{deny}: {error}");
        }
    }

    /// A post-turn validator names its validator as the target; without one
    /// there is nothing to gate with.
    #[tokio::test]
    async fn a_post_turn_validator_needs_a_target() {
        let deps = disconnected_deps();
        let engine = deps.engine().await;
        let result = invoke(
            &deps,
            &engine,
            &policy_allowing(&["*"]),
            OBSERVE_ID,
            None,
            &json!({ "function_id": crate::hooks::ON_POST_TURN_FN }),
            "owner",
            false,
            None,
        )
        .await;
        assert!(result.is_error);
        assert!(
            result.details["error"]
                .as_str()
                .unwrap()
                .contains("target.function_id")
        );
    }

    /// A running step holds its session lock across function execution and
    /// `harness::function::call` takes that lock: an agent reaching it for
    /// its own session would deadlock, even with an allow-all policy.
    #[tokio::test]
    async fn agents_cannot_reenter_the_function_call_pipeline() {
        let id = crate::functions::FUNCTION_CALL_ID;
        assert_eq!(id, "harness::function::call");
        assert!(agent_call_forbidden(id));
        let deps = disconnected_deps();
        let engine = deps.engine().await;
        let policy = policy_allowing(&["*"]);
        let result = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            invoke(
                &deps,
                &engine,
                &policy,
                id,
                None,
                &json!({}),
                "owner",
                true,
                None,
            ),
        )
        .await
        .expect("the denial completes locally without taking the session lock");
        assert!(result.is_error);
        assert_eq!(result.details["error"], "policy_denied");
    }

    #[test]
    fn ordinary_provider_and_state_binding_targets_remain_allowed() {
        let policy = policy_allowing(&["*"]);
        for id in [
            "provider::openai-codex::stream",
            "provider::openai-codex::models",
            "provider::openai::stream",
            "state::get",
            "state::list",
            "state::set",
            "state::compare-and-set",
            "provider::openai-codex::login-info",
            "provider::openai-codex::authenticate",
            "provider-openai-codex::state-info",
            "engine::observers::list",
        ] {
            assert!(
                !agent_call_forbidden(id),
                "{id} must stay directly callable"
            );
            assert!(
                validate_call_target(id, &policy).is_ok(),
                "{id} must stay callable"
            );
        }
    }

    /// A delivered call runs with WORKER authority outside the turn loop, so
    /// the observer's own policy is the only thing standing between a
    /// narrowed session and every function on the bus.
    #[test]
    fn call_target_must_be_callable_by_the_observer() {
        let policy = policy_allowing(&["fp::*", "state::get"]);
        assert!(validate_call_target("fp::pipe", &policy).is_ok());
        assert!(validate_call_target("state::get", &policy).is_ok());

        let err = validate_call_target("shell::run", &policy).unwrap_err();
        assert!(
            err.contains("not permitted by this session's dispatch policy"),
            "unhelpful error: {err}"
        );
        assert!(
            validate_call_target("", &policy)
                .unwrap_err()
                .contains("must name the function")
        );
    }

    /// Prevents: a binding that calls workflow::start with a forged
    /// `caller_fs_root`, which the skipped pre-call hook would have replaced.
    #[test]
    fn workflow_start_is_not_a_binding_target() {
        let policy = policy_allowing(&["workflow::*"]);
        let err = validate_call_target("workflow::start", &policy).unwrap_err();
        assert!(
            err.contains("skips the pre-call hook that stamps the caller"),
            "unhelpful error: {err}"
        );
        assert!(validate_call_target("workflow::status", &policy).is_ok());
        // A delivered submit could name another node's session as its own.
        let submit = policy_allowing(&["workflow-result::*"]);
        assert!(validate_call_target("workflow-result::submit", &submit).is_err());
    }

    /// Prevents: a binding or post-turn validator on coder::scaffold-worker
    /// whose delivered payload sets `start: true`, running compose::add with
    /// the ide's authority for a session that may not call it (both delivery
    /// paths dispatch raw, outside the turn's scaffold_start_denial).
    #[test]
    fn a_scaffold_reaction_needs_compose_add() {
        let coder_only = policy_allowing(&["coder::*"]);
        let err = validate_call_target("coder::scaffold-worker", &coder_only).unwrap_err();
        assert!(err.contains("needs compose::add"), "unhelpful error: {err}");
        assert!(validate_call_target("coder::read-file", &coder_only).is_ok());
        let with_add = policy_allowing(&["coder::*", "compose::add"]);
        assert!(validate_call_target("coder::scaffold-worker", &with_add).is_ok());
        // Another machine's adds to a stack of its own, whatever the policy says.
        let laptop = "laptop::coder::scaffold-worker";
        let err = validate_call_target(laptop, &policy_allowing(&["*"])).unwrap_err();
        assert!(err.contains("in another namespace can't start"), "{err}");
    }

    /// Prevents: a starting scaffold whose compose::add the approval gate
    /// would hold running unseen inside the ide. Only `allow` (or no gate)
    /// lets the start through; otherwise the agent's own compose::add goes
    /// through the gate.
    #[test]
    fn a_scaffold_starts_only_when_its_compose_add_is_approved() {
        let default = json!({ "template": "worker-node-ade", "name": "orders" });
        let explicit = json!({ "template": "worker-node-ade", "name": "orders", "start": true });
        let held = || {
            Ok(Verdict::Withheld {
                verdict: "hold".into(),
                reason: "no rule matched".into(),
            })
        };

        assert!(matches!(
            start_after_approval(&default, Ok(Verdict::Allow)),
            call::StartGate::Pass
        ));
        let call::StartGate::FilesOnly(sent, note) = start_after_approval(&default, held()) else {
            panic!("a held compose::add must leave a defaulted start files-only");
        };
        assert_eq!(sent["start"], json!(false));
        assert!(
            note.contains("`hold`") && note.contains("Not started"),
            "{note}"
        );
        let call::StartGate::Deny(denied) = start_after_approval(&explicit, held()) else {
            panic!("an explicit start with a held compose::add must be refused");
        };
        assert_eq!(denied.details["error"]["code"], "scaffold_start_denied");
        // An undetermined verdict fails closed.
        assert!(matches!(
            start_after_approval(&default, Err("timeout".into())),
            call::StartGate::FilesOnly(..)
        ));
    }

    /// A call re-entering the harness's control plane is refused even when the
    /// policy would allow it — a binding can notify its owner or call a plain
    /// function, never start an agent. `harness::spawn` lands here too, with
    /// the direct-spawn migration named in the error.
    #[test]
    fn harness_internal_targets_are_never_call_targets() {
        let wide_open = policy_allowing(&["*"]);
        for internal in [
            "harness::spawn",
            "harness::send",
            "harness::function::call",
            "harness::turn",
        ] {
            let err = validate_call_target(internal, &wide_open).unwrap_err();
            assert!(
                err.contains("not a binding target"),
                "{internal} must be refused: {err}"
            );
        }
        let spawn_err = validate_call_target("harness::spawn", &wide_open).unwrap_err();
        assert!(
            spawn_err.contains("Spawn children directly"),
            "the migration must be named: {spawn_err}"
        );
    }

    /// Only a genuinely absent approval worker may fail open: with no gate,
    /// a direct call needs no approval either. A transport or state failure
    /// must fail closed, or an outage silently becomes a permission grant.
    #[test]
    fn only_an_absent_approval_worker_reads_as_open() {
        for absent in [
            "function_not_found: approval::evaluate",
            "engine: no worker registered for approval::evaluate",
            "call failed: unregistered function",
            "approval::evaluate not found",
        ] {
            assert!(is_function_absent(absent), "must read as absent: {absent}");
        }
        for real_failure in [
            "approval/state_unavailable: state::get timed out",
            "timeout waiting for approval::evaluate",
            "connection reset",
            "approval/invalid_payload: session_id must be non-empty",
        ] {
            assert!(
                !is_function_absent(real_failure),
                "must fail closed: {real_failure}"
            );
        }
    }

    #[test]
    fn a_call_target_rejects_sub_agent_keys_and_bad_pointers() {
        // A `task` here means the caller wanted a spawn binding; refusing it
        // beats silently wiring a call that fires with an empty template.
        let err = serde_json::from_value::<ObserveRequest>(json!({
            "function_id": STATE_ON_CHANGED_FN,
            "target": { "function_id": "state::set", "task": "do it" }
        }))
        .unwrap_err()
        .to_string();
        assert!(err.contains("task"), "{err}");
        // A pointer that is not a pointer is a per-event no-op at delivery.
        assert!(validate_event_into(Some("value")).is_err());
        // The valid shapes pass, including the empty-pointer whole-payload form.
        assert!(validate_event_into(Some("/args/event")).is_ok());
        assert!(validate_event_into(Some("")).is_ok());
        assert!(validate_event_into(None).is_ok());

        let explicit: BindingTarget = serde_json::from_value(json!({
            "function_id": "state::set",
            "event_into": "not/a/pointer",
        }))
        .unwrap();
        assert!(validate_event_into(explicit.event_into.as_deref()).is_err());
    }

    #[test]
    fn lifecycle_integers_accept_whole_number_floats() {
        let parse = |lifecycle: Value| {
            serde_json::from_value::<ObserveRequest>(json!({
                "function_id": STATE_ON_CHANGED_FN,
                "lifecycle": lifecycle
            }))
        };
        let l = parse(json!({ "expires_in_ms": 600_000.0, "max_fires": 3.0 }))
            .unwrap()
            .lifecycle
            .unwrap();
        assert_eq!((l.expires_in_ms, l.max_fires), (Some(600_000), Some(3)));
        let l = parse(json!({ "expires_in_ms": 600_000, "max_fires": null }))
            .unwrap()
            .lifecycle
            .unwrap();
        assert_eq!((l.expires_in_ms, l.max_fires), (Some(600_000), None));
        assert_eq!(parse(json!({})).unwrap().lifecycle.unwrap().max_fires, None);

        let err = parse(json!({ "expires_in_ms": 0.5 }))
            .unwrap_err()
            .to_string();
        assert!(err.contains("`expires_in_ms`"), "{err}");
        let err = parse(json!({ "max_fires": 2.5 })).unwrap_err().to_string();
        assert!(err.contains("`max_fires`"), "{err}");
        // A float reads over the field's own range: 2^63 fits `max_fires`, 2^64 does not.
        let l = parse(json!({ "max_fires": 9_223_372_036_854_775_808.0_f64 }))
            .unwrap()
            .lifecycle
            .unwrap();
        assert_eq!(l.max_fires, Some(1 << 63));
        assert!(parse(json!({ "max_fires": 18_446_744_073_709_551_616.0_f64 })).is_err());
        assert!(parse(json!({ "expires_in_ms": 9_223_372_036_854_775_808.0_f64 })).is_err());
        let err = parse(json!({ "max_fires": -1 })).unwrap_err().to_string();
        assert!(err.contains("`max_fires`"), "{err}");
    }

    #[test]
    fn event_action_must_be_non_empty_text() {
        assert!(validate_event_action(None).is_ok());
        assert!(validate_event_action(Some("new Explorer message received")).is_ok());
        assert!(validate_event_action(Some("  ")).is_err());
        assert!(
            serde_json::from_value::<ObserveRequest>(json!({
                "function_id": STATE_ON_CHANGED_FN,
                "action": 7
            }))
            .is_err()
        );
    }

    #[test]
    fn collecting_is_refused_where_nothing_is_collected() {
        let check = |mut observe: Value| {
            observe["collect"] = json!(true);
            let req = req(observe);
            validate_collect(&req, effective_once(&req))
        };
        let row = "database::on-row-changed";
        assert!(check(json!({ "function_id": row, "once": false })).is_ok());
        assert!(check(json!({ "function_id": row })).is_err());
        assert!(check(json!({ "function_id": CRON_ON_TICK_FN, "once": false })).is_err());
        let call =
            json!({ "function_id": row, "once": false, "target": { "function_id": "x::y" } });
        assert!(check(call).is_err());
        let plain = req(json!({ "function_id": row }));
        assert!(validate_collect(&plain, true).is_ok());
    }

    #[test]
    fn a_rule_is_kept_whole_or_refused() {
        let check = |text: String| validate_rule(Some(&Rule { text, how: None }));
        assert!(validate_rule(None).is_ok());
        assert!(check("every time the build fails, look why".into()).is_ok());
        assert!(check(" \n ".into()).is_err());
        assert!(check("é".repeat(RULE_MAX)).is_ok());
        let err = check("é".repeat(RULE_MAX + 1)).unwrap_err().to_string();
        assert!(err.contains("1001 characters"), "{err}");
        let how = |how: &str| {
            let rule = json!({ "text": "x", "how": how });
            validate_rule(Some(&serde_json::from_value(rule).unwrap()))
        };
        assert!(how("Harald is harald@example.com").is_ok());
        assert!(how(" ").is_err());
    }

    /// Prevents: a rule meant for more than this session being taken for one
    /// of this session by a harness that cannot do it.
    #[test]
    fn a_rule_refuses_a_field_it_does_not_know() {
        let parse = |rule: Value| {
            serde_json::from_value::<ObserveRequest>(json!({
                "function_id": STATE_ON_CHANGED_FN,
                "rule": rule,
            }))
        };
        assert!(parse(json!({ "text": "tidy up" })).is_ok());
        assert!(parse(json!({ "text": "tidy up", "reach": "project" })).is_err());
        assert!(parse(json!({})).is_err());
    }

    /// Prevents: an observer stored before rules existed getting a twin when
    /// the agent asks for the same thing again after the update.
    #[test]
    fn the_dedup_key_names_a_rule_only_when_there_is_one() {
        let without = req(json!({ "function_id": STATE_ON_CHANGED_FN }));
        assert_eq!(registration_dedup_key(&without, false).get("rule"), None);
        let with = req(json!({
            "function_id": STATE_ON_CHANGED_FN,
            "rule": { "text": "tidy up" },
        }));
        let key = registration_dedup_key(&with, false);
        assert_eq!(key["rule"], json!({ "text": "tidy up" }));
    }

    #[test]
    fn the_dedup_key_reads_a_timer_float_as_its_integer() {
        let timer = |args: Value| {
            let r = req(json!({ "function_id": crate::timer::ON_TIMER_FN, "args": args }));
            registration_dedup_key(&r, true)
        };
        // A retry that writes the same deadline as an integer is the same request.
        assert_eq!(
            timer(json!({ "in_ms": 600_000.0 })),
            timer(json!({ "in_ms": 600_000 }))
        );
        assert_eq!(
            timer(json!({ "at": 1_700_000_000_000.0_f64 })),
            timer(json!({ "at": 1_700_000_000_000_i64 }))
        );
        assert_ne!(
            timer(json!({ "in_ms": 600_000 })),
            timer(json!({ "in_ms": 600_001 }))
        );
    }

    #[test]
    fn the_dedup_key_covers_the_target_too() {
        // Two observes that differ ONLY in their target must not dedup onto
        // each other — the second would silently return the first binding's
        // id.
        let mut a = req(state(Some("run"), None));
        let mut b = req(state(Some("run"), None));
        a.target = Some(crate::bindings::BindingTarget::new("state::set"));
        b.target = Some(crate::bindings::BindingTarget::new("state::delete"));
        assert_ne!(
            registration_dedup_key(&a, true),
            registration_dedup_key(&b, true)
        );
        // Same request twice still matches itself.
        assert_eq!(
            registration_dedup_key(&a, true),
            registration_dedup_key(&a, true)
        );
        // Args and filters are part of what is observed.
        let other_scope = req(state(Some("other"), None));
        assert_ne!(
            registration_dedup_key(&a, true),
            registration_dedup_key(&other_scope, true)
        );
    }

    #[test]
    fn the_dedup_key_uses_raw_timers_and_normalized_lifecycle() {
        let r = req(json!({
            "function_id": crate::timer::ON_TIMER_FN,
            "args": { "in_ms": 250 },
            "lifecycle": { "once": true, "max_fires": 1, "expires_in_ms": 1234 },
        }));
        let key = registration_dedup_key(&r, effective_once(&r));
        assert_eq!(key["args"], json!({ "in_ms": 250 }));
        // Relative on purpose: a model retry re-sends the same relative
        // request, so the key matches even though each attempt would resolve
        // a different absolute instant.
        assert_eq!(
            key["lifecycle"],
            json!({ "once": true, "max_fires": 1, "expires_in_ms": 1234 })
        );

        let mut different = r.clone();
        different.lifecycle.as_mut().unwrap().expires_in_ms = Some(5678);
        assert_ne!(
            registration_dedup_key(&r, true),
            registration_dedup_key(&different, true)
        );
    }

    #[test]
    fn approval_probe_carries_the_arguments_it_authorizes() {
        let arguments = json!({ "command": "rm", "path": "/tmp/x" });
        let payload = approval_probe_payload("s_1", "shell::exec", None, &arguments, true);
        assert_eq!(payload["limited"], true);
        assert_eq!(payload["session_id"], "s_1");
        assert_eq!(payload["function_id"], "shell::exec");
        assert_eq!(payload["arguments"], arguments);
        let implicit = crate::clients::engine::resolve_namespace("shell::exec", None);
        assert_eq!(payload["namespace"], implicit);
        assert_eq!(payload["implicit_namespace"], implicit);
    }

    #[test]
    fn stringified_args_and_filters_are_parsed_back_into_objects() {
        // deepwork leads sent objects as JSON strings; the worker refused
        // them and the observer never fired. Reconciliation repairs both.
        let (_, schema) = control_contract(OBSERVE_ID).unwrap();
        let reconciled = crate::reconcile::coerce(
            &schema,
            &json!({
                "function_id": STATE_ON_CHANGED_FN,
                "filters": "{\"input.scope\":{\"$eq\":\"run-r1\"}}",
                "args": "{\"expression\":\"0 * * * * *\"}",
            }),
        )
        .expect("stringified objects are repairable");
        assert_eq!(
            reconciled.arguments["filters"],
            json!({ "input.scope": { "$eq": "run-r1" } })
        );
        assert_eq!(
            reconciled.arguments["args"],
            json!({ "expression": "0 * * * * *" })
        );
    }

    #[test]
    fn only_an_object_or_absent_args_and_filters_are_accepted() {
        for field in ["args", "filters"] {
            assert!(validate_object(field, &json!({ "scope": "run" })).is_ok());
            assert!(validate_object(field, &Value::Null).is_ok());
            for bad in [json!("{\"scope\":\"run\"}"), json!(["run"]), json!(7)] {
                let Err(HarnessError::InvalidRequest(msg)) = validate_object(field, &bad) else {
                    panic!("{bad} must be refused");
                };
                assert!(msg.contains("must be a JSON object"), "{msg}");
                assert!(msg.contains(field), "{msg}");
            }
        }
    }

    #[test]
    fn a_no_args_refusal_points_at_filters_and_others_get_no_hint() {
        let reason = "INVALID_ARGS: `state::on-changed` takes no args: it declares no args_format";
        assert_eq!(
            format!("{reason}{}", no_args_hint(reason)),
            "INVALID_ARGS: `state::on-changed` takes no args: it declares no args_format. Drop \
             `args` and choose calls with `filters` on its `input.<field>` instead, e.g. \
             {\"input.scope\": {\"$eq\": \"<scope>\"}, \"input.key\": {\"$eq\": \"<key>\"}}."
        );
        assert_eq!(
            no_args_hint("FORBIDDEN: `state::on-changed` takes no args"),
            ""
        );
    }

    /// A direct call has no calling turn to take its session from: it must
    /// name one, and is refused before any engine read when it does not.
    #[tokio::test]
    async fn direct_calls_without_a_session_id_are_refused_with_the_way_out() {
        let deps = disconnected_deps();
        for session in [json!(null), json!("")] {
            let observe = serde_json::from_value::<DirectObserveRequest>(json!({
                "session_id": session, "function_id": STATE_ON_CHANGED_FN
            }))
            .unwrap();
            let err = direct_observe(&deps, observe)
                .await
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("harness::observe outside a turn needs `session_id`"),
                "{err}"
            );
            let unobserve = serde_json::from_value::<DirectUnobserveRequest>(
                json!({ "session_id": session, "id": "sub_1" }),
            )
            .unwrap();
            let err = direct_unobserve(&deps, unobserve)
                .await
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("harness::unobserve outside a turn needs `session_id`"),
                "{err}"
            );
        }
    }

    /// The direct contract is the in-turn one plus `session_id`, read with
    /// the same field rules, and tolerant of the keys the engine injects.
    #[test]
    fn the_direct_request_is_the_in_turn_one_plus_the_session() {
        let req = serde_json::from_value::<DirectObserveRequest>(json!({
            "session_id": "s1", "function_id": STATE_ON_CHANGED_FN, "_caller_worker_id": "w",
            "lifecycle": { "max_fires": 2, "expires_in_ms": 1234 }
        }))
        .unwrap();
        assert_eq!(req.session_id.as_deref(), Some("s1"));
        let lifecycle = req.observe.lifecycle.unwrap();
        assert_eq!(
            (lifecycle.max_fires, lifecycle.expires_in_ms),
            (Some(2), Some(1234))
        );
        let err = serde_json::from_value::<DirectObserveRequest>(json!({
            "session_id": "s1", "function_id": STATE_ON_CHANGED_FN,
            "lifecycle": { "expires_at": 1 }
        }))
        .unwrap_err();
        assert!(err.to_string().contains("expires_at"), "{err}");
        let req = serde_json::from_value::<DirectUnobserveRequest>(
            json!({ "session_id": "s1", "id": "sub_1", "_caller_worker_id": "w" }),
        )
        .unwrap();
        assert_eq!(req.unobserve.id, "sub_1");

        // The model-visible contract never offers a session to observe for.
        for id in [OBSERVE_ID, UNOBSERVE_ID] {
            let (_, schema) = control_contract(id).unwrap();
            assert!(schema["properties"].get("session_id").is_none(), "{id}");
        }
        let direct = crate::surface::schema_value::<DirectObserveRequest>();
        assert!(direct["properties"].get("session_id").is_some());
        assert!(direct["properties"].get("function_id").is_some());
    }
}
