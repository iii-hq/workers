//! The `approval::*` functions. Each `<verb>.rs` holds a
//! `pub async fn handle(deps, req)` that the registration closure wraps;
//! tests call the same `handle` functions directly, so engine-free tests
//! exercise the exact production code path.

pub mod approve_always;
pub mod clear_settings;
pub mod consume_receipt;
pub mod evaluate;
pub mod filesystem_access_watch;
pub mod gate;
pub mod get_pending;
pub mod get_settings;
pub mod let_through;
pub mod list_pending;
pub mod on_session_deleted;
pub mod on_turn_completed;
pub mod purge;
pub mod resolve;
pub mod set_mode;

pub mod add_always_allow;
pub mod remove_always_allow;

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::config::WorkerConfig;
use crate::configuration::ConfigCell;
use crate::error::ApprovalError;
use crate::events::EventSink;

// ---------------------------------------------------------------------------
// Function ID + description constants — single source of truth consumed by
// both register_all and catalog().
// ---------------------------------------------------------------------------

pub const GATE_ID: &str = "approval::gate";
pub const GATE_DESC: &str = "pre_call hook (observer of harness::hook::on-pre-call): evaluate the permission model and answer continue / deny / hold; writes the pending inbox record on hold. Called by the harness only.";

pub const FILESYSTEM_ACCESS_WATCH_ID: &str = "approval::filesystem-access-watch";
pub const FILESYSTEM_ACCESS_WATCH_DESC: &str = "post_call hook (observer of harness::hook::on-post-call): watch shell::*/coder::* dispatch failures for a jail-scope filesystem_access_request and hold a filesystem_access pending approval for it. Called by the harness only.";

pub const RESOLVE_ID: &str = "approval::resolve";
pub const RESOLVE_DESC: &str = "Apply a human decision to a held call: release it for execution (allow) or deliver a denial (deny). Only a caller the gate's `deciders` names (by default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`).";

pub const LIST_PENDING_ID: &str = "approval::list-pending";
pub const LIST_PENDING_DESC: &str = "The pending inbox across sessions, with tenancy filters; the catch-up path for notification workers after a restart.";

pub const GET_PENDING_ID: &str = "approval::get-pending";
pub const GET_PENDING_DESC: &str = "Read one pending record; null when resolved or unknown.";

pub const SET_MODE_ID: &str = "approval::set-mode";
pub const SET_MODE_DESC: &str = "Set the session's permission mode (manual / auto / full). Only a caller the gate's `deciders` names (by default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`).";

pub const ADD_ALWAYS_ALLOW_ID: &str = "approval::add-always-allow";
pub const ADD_ALWAYS_ALLOW_DESC: &str = "Add a function to the session's auto-mode trust list (idempotent). Only a caller the gate's `deciders` names (by default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`).";

pub const REMOVE_ALWAYS_ALLOW_ID: &str = "approval::remove-always-allow";
pub const REMOVE_ALWAYS_ALLOW_DESC: &str = "Remove a function from the session's auto-mode trust list (no-op when absent). Only a caller the gate's `deciders` names (by default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`).";

pub const APPROVE_ALWAYS_ID: &str = "approval::approve-always";
pub const APPROVE_ALWAYS_DESC: &str = "Record a per-session 'approve always' grant (honoured in every mode). Only a caller the gate's `deciders` names (by default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`).";

pub const LET_THROUGH_ID: &str = "approval::let-through";
pub const LET_THROUGH_DESC: &str = "Say that the session's own limits do the asking there: a call that never, always_ask, the mode, the rules and the policy all left undecided is not held, while the harness says the session has limits. Only a caller the gate's `deciders` names (by default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`).";

pub const EVALUATE_ID: &str = "approval::evaluate";
pub const EVALUATE_DESC: &str = "Report what approval::gate WOULD decide for a function id (allow / deny / needs_approval) without deciding it: no pending record, no writes. Called by the harness before an agent observes a function with an ordinary function as the target, since an observer's target runs outside any turn and cannot ask a human.";

pub const CONSUME_RECEIPT_ID: &str = "approval::receipt::consume";
pub const CONSUME_RECEIPT_DESC: &str = "Ask, from inside a function, whether a connection the gate's deciders name allowed exactly this call through approval::resolve: takes the single-use receipt for these session, function, namespace and arguments (compared by sha256 of canonical JSON) and answers approved: true once, with that connection's name. A connection chooses its own name, so this is no proof that a person allowed it. An allow by a caller only * admits does not count. Grants, mode full, allow rules, policy allows and calls left to the session's own limits leave no receipt.";

pub const GET_SETTINGS_ID: &str = "approval::get-settings";
pub const GET_SETTINGS_DESC: &str = "Read the session's effective settings (stored record or configuration defaults); never writes.";

pub const CLEAR_SETTINGS_ID: &str = "approval::clear-settings";
pub const CLEAR_SETTINGS_DESC: &str = "Drop the session's stored settings record (revert to configuration defaults). Only a caller the gate's `deciders` names (by default every caller but `harness`, `mcp-server`, `iii-engine` and those named `rbac-proxy:…`).";

pub const ON_SESSION_DELETED_ID: &str = "approval::on-session-deleted";
pub const ON_SESSION_DELETED_DESC: &str =
    "Internal: observer of session::on-deleted (purge the session's settings and pending records).";

pub const ON_TURN_COMPLETED_ID: &str = "approval::on-turn-completed";
pub const ON_TURN_COMPLETED_DESC: &str =
    "Internal: observer of harness::on-turn-completed (purge the turn's pending records).";

/// Everything a function handler needs.
pub struct Deps {
    pub iii: Arc<IIIClient>,
    pub sink: Arc<dyn EventSink>,
    /// Hot-swappable config snapshot, sourced from the `configuration`
    /// worker and reloaded live (see [`crate::configuration`]).
    pub config: ConfigCell,
    /// Approval receipts in flight (see [`crate::receipts`]).
    pub receipts: crate::receipts::ReceiptStore,
    /// The gate's own copy of each call it holds (see [`crate::held`]).
    pub held: crate::held::HeldCalls,
}

impl Deps {
    /// Take a cheap snapshot of the current config. Handlers call this
    /// once at the top of a request and read fields off the returned
    /// `Arc`; a concurrent hot-reload swaps the cell without disturbing
    /// snapshots already taken.
    pub async fn config(&self) -> Arc<WorkerConfig> {
        self.config.read().await.clone()
    }
}

/// Metadata on `approval::gate`: tells the harness this gate judges a call
/// by its namespace. A harness that sees an older gate refuses calls in
/// another namespace.
pub fn gate_metadata() -> serde_json::Value {
    serde_json::json!({ "call_namespace": true })
}

/// Grant writes: an empty namespace is an error, never `None` (that would
/// widen the grant to the implicit namespace).
pub(crate) fn validate_namespace(
    namespace: Option<&str>,
) -> Result<(), crate::error::ApprovalError> {
    match namespace {
        Some(ns) if ns.trim().is_empty() => Err(crate::error::ApprovalError::InvalidPayload(
            "namespace must be a non-empty string".to_string(),
        )),
        _ => Ok(()),
    }
}

/// Wrap one typed handler, mapping `ApprovalError` into the wire error
/// shape (`code: message`).
fn registration<Req, Resp, F, Fut>(
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    handler: F,
) -> RegisterFunction
where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, ApprovalError>> + Send + 'static,
{
    let deps = deps.clone();
    let decides = DECISION_IDS.contains(&id);
    let observable = !UNOBSERVABLE_IDS.contains(&id);
    let id = id.to_string();
    RegisterFunction::new_async(move |req: Req| {
        let deps = deps.clone();
        let handler = handler.clone();
        let id = id.clone();
        async move {
            if decides {
                require_decider(&deps, &id).await?;
            }
            handler(deps, req).await.map_err(Error::from)
        }
    })
    .description(description)
    .observable(observable)
}

/// Register one typed handler under `id`.
fn register<Req, Resp, F, Fut>(
    iii: &Arc<IIIClient>,
    deps: &Arc<Deps>,
    id: &str,
    description: &str,
    handler: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, ApprovalError>> + Send + 'static,
{
    iii.register_function(id, registration(deps, id, description, handler));
}

/// The functions that decide for a person: only a caller the configuration's
/// `deciders` names may call them (see [`crate::deciders`]).
pub const DECISION_IDS: &[&str] = &[
    RESOLVE_ID,
    APPROVE_ALWAYS_ID,
    LET_THROUGH_ID,
    SET_MODE_ID,
    ADD_ALWAYS_ALLOW_ID,
    REMOVE_ALWAYS_ALLOW_ID,
    CLEAR_SETTINGS_ID,
];

/// Functions whose payloads carry a held call's whole arguments (or a
/// decider's view of them): nobody may observe them.
pub const UNOBSERVABLE_IDS: &[&str] = &[GATE_ID, GET_PENDING_ID, CONSUME_RECEIPT_ID];

/// Refuse a decision from a caller `deciders` does not name.
pub async fn require_decider(deps: &Deps, function_id: &str) -> Result<(), ApprovalError> {
    let caller = crate::deciders::caller_name();
    let deciders = deps.config().await.deciders.clone();
    crate::deciders::admits(&deciders, caller.as_deref()).map_err(|why| {
        tracing::warn!(
            function_id,
            caller = caller.as_deref().unwrap_or("<none>"),
            "approval-gate refused a decision: {why}"
        );
        ApprovalError::NotADecider(why)
    })
}

pub fn register_all(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    iii.register_function(
        GATE_ID,
        registration(deps, GATE_ID, GATE_DESC, |d, r| async move {
            gate::handle(&d, r).await
        })
        .metadata(gate_metadata()),
    );
    register(
        iii,
        deps,
        FILESYSTEM_ACCESS_WATCH_ID,
        FILESYSTEM_ACCESS_WATCH_DESC,
        |d, r| async move { filesystem_access_watch::handle(&d, r).await },
    );
    register(iii, deps, RESOLVE_ID, RESOLVE_DESC, |d, r| async move {
        resolve::handle(&d, r).await
    });
    register(iii, deps, EVALUATE_ID, EVALUATE_DESC, |d, r| async move {
        evaluate::handle(&d, r).await
    });
    register(
        iii,
        deps,
        LIST_PENDING_ID,
        LIST_PENDING_DESC,
        |d, r| async move { list_pending::handle(&d, r).await },
    );
    register(
        iii,
        deps,
        GET_PENDING_ID,
        GET_PENDING_DESC,
        |d, r| async move { get_pending::handle(&d, r).await },
    );
    register(iii, deps, SET_MODE_ID, SET_MODE_DESC, |d, r| async move {
        set_mode::handle(&d, r).await
    });
    register(
        iii,
        deps,
        ADD_ALWAYS_ALLOW_ID,
        ADD_ALWAYS_ALLOW_DESC,
        |d, r| async move { add_always_allow::handle(&d, r).await },
    );
    register(
        iii,
        deps,
        REMOVE_ALWAYS_ALLOW_ID,
        REMOVE_ALWAYS_ALLOW_DESC,
        |d, r| async move { remove_always_allow::handle(&d, r).await },
    );
    register(
        iii,
        deps,
        APPROVE_ALWAYS_ID,
        APPROVE_ALWAYS_DESC,
        |d, r| async move { approve_always::handle(&d, r).await },
    );
    register(
        iii,
        deps,
        LET_THROUGH_ID,
        LET_THROUGH_DESC,
        |d, r| async move { let_through::handle(&d, r).await },
    );
    register(
        iii,
        deps,
        CONSUME_RECEIPT_ID,
        CONSUME_RECEIPT_DESC,
        |d, r| async move { consume_receipt::handle(&d, r).await },
    );
    register(
        iii,
        deps,
        GET_SETTINGS_ID,
        GET_SETTINGS_DESC,
        |d, r| async move { get_settings::handle(&d, r).await },
    );
    register(
        iii,
        deps,
        CLEAR_SETTINGS_ID,
        CLEAR_SETTINGS_DESC,
        |d, r| async move { clear_settings::handle(&d, r).await },
    );
    register(
        iii,
        deps,
        ON_SESSION_DELETED_ID,
        ON_SESSION_DELETED_DESC,
        |d, r| async move { on_session_deleted::handle_delivered(&d, r).await },
    );
    register(
        iii,
        deps,
        ON_TURN_COMPLETED_ID,
        ON_TURN_COMPLETED_DESC,
        |d, r| async move { on_turn_completed::handle_delivered(&d, r).await },
    );

    tracing::info!("all approval::* functions registered");
}

// ---------------------------------------------------------------------------
// Wire-surface catalog — golden-tested in tests/schemas.rs.
// ---------------------------------------------------------------------------

/// One function's complete agent-facing wire surface: id, registration
/// description, and the schemars-derived request/response schemas.
pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

/// Schema generation MUST mirror iii-sdk's internal `json_schema_for`
/// (`SchemaSettings::draft07()` on the handler's request/response types):
/// `RegisterFunction::new_async` auto-extracts schemas from the SAME structs
/// referenced here, with the same schemars 0.8 generator settings, so a
/// catalog snapshot pins exactly what registration emits.
fn schema_of<T: schemars::JsonSchema>() -> schemars::schema::RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

fn spec<Req, Resp>(function_id: &'static str, description: &'static str) -> FunctionSpec
where
    Req: schemars::JsonSchema,
    Resp: schemars::JsonSchema,
{
    FunctionSpec {
        function_id,
        description,
        request_schema: schema_of::<Req>(),
        response_schema: schema_of::<Resp>(),
    }
}

/// The full wire-surface catalog, in registration order. Golden-tested in
/// `tests/schemas.rs`; keep in lockstep with `register_all`.
pub fn catalog() -> Vec<FunctionSpec> {
    use crate::types::{
        AlwaysAllowMutationRequest, ApproveAlwaysRequest, ClearSettingsRequest,
        ClearSettingsResponse, ConsumeReceiptRequest, ConsumeReceiptResponse, EvaluateRequest,
        EvaluateResponse, EventAck, GetPendingRequest, GetPendingResponse, GetSettingsRequest,
        GetSettingsResponse, HookInput, HookOutput, LetThroughRequest, ListPendingRequest,
        ListPendingResponse, ResolveRequest, ResolveResponse, SetModeRequest, SettingsResponse,
    };
    use on_session_deleted::SessionDeletedEvent;
    use on_turn_completed::TurnCompletedEvent;

    vec![
        spec::<HookInput, HookOutput>(GATE_ID, GATE_DESC),
        spec::<HookInput, HookOutput>(FILESYSTEM_ACCESS_WATCH_ID, FILESYSTEM_ACCESS_WATCH_DESC),
        spec::<ResolveRequest, ResolveResponse>(RESOLVE_ID, RESOLVE_DESC),
        spec::<EvaluateRequest, EvaluateResponse>(EVALUATE_ID, EVALUATE_DESC),
        spec::<ListPendingRequest, ListPendingResponse>(LIST_PENDING_ID, LIST_PENDING_DESC),
        spec::<GetPendingRequest, Option<GetPendingResponse>>(GET_PENDING_ID, GET_PENDING_DESC),
        spec::<SetModeRequest, SettingsResponse>(SET_MODE_ID, SET_MODE_DESC),
        spec::<AlwaysAllowMutationRequest, SettingsResponse>(
            ADD_ALWAYS_ALLOW_ID,
            ADD_ALWAYS_ALLOW_DESC,
        ),
        spec::<AlwaysAllowMutationRequest, SettingsResponse>(
            REMOVE_ALWAYS_ALLOW_ID,
            REMOVE_ALWAYS_ALLOW_DESC,
        ),
        spec::<ApproveAlwaysRequest, SettingsResponse>(APPROVE_ALWAYS_ID, APPROVE_ALWAYS_DESC),
        spec::<LetThroughRequest, SettingsResponse>(LET_THROUGH_ID, LET_THROUGH_DESC),
        spec::<ConsumeReceiptRequest, ConsumeReceiptResponse>(
            CONSUME_RECEIPT_ID,
            CONSUME_RECEIPT_DESC,
        ),
        spec::<GetSettingsRequest, GetSettingsResponse>(GET_SETTINGS_ID, GET_SETTINGS_DESC),
        spec::<ClearSettingsRequest, ClearSettingsResponse>(CLEAR_SETTINGS_ID, CLEAR_SETTINGS_DESC),
        spec::<crate::observed::Delivered<SessionDeletedEvent>, EventAck>(
            ON_SESSION_DELETED_ID,
            ON_SESSION_DELETED_DESC,
        ),
        spec::<crate::observed::Delivered<TurnCompletedEvent>, EventAck>(
            ON_TURN_COMPLETED_ID,
            ON_TURN_COMPLETED_DESC,
        ),
    ]
}

// ---------------------------------------------------------------------------
// Event function catalog.
// ---------------------------------------------------------------------------

/// The two event functions registered by `events::register_functions`, in
/// registration order. Each handler returns the event it is called with, so
/// the request and response schemas are the event's. Golden-tested in
/// `tests/schemas.rs`.
pub fn event_catalog() -> Vec<FunctionSpec> {
    use crate::events::{
        ON_PENDING_CREATED_DESC, ON_PENDING_CREATED_FN, ON_PENDING_RESOLVED_DESC,
        ON_PENDING_RESOLVED_FN,
    };
    use crate::types::{PendingCreatedEvent, PendingResolvedEvent};

    vec![
        spec::<PendingCreatedEvent, PendingCreatedEvent>(
            ON_PENDING_CREATED_FN,
            ON_PENDING_CREATED_DESC,
        ),
        spec::<PendingResolvedEvent, PendingResolvedEvent>(
            ON_PENDING_RESOLVED_FN,
            ON_PENDING_RESOLVED_DESC,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::{DECISION_IDS, catalog, validate_namespace};

    /// Prevents: a function meant for a person alone that `deciders` does not
    /// guard. One described as only for a decider is in `DECISION_IDS`, and
    /// none still says "Human/console-only", as they did before the list.
    #[test]
    fn every_function_for_a_person_asks_who_decides() {
        for spec in catalog() {
            let (id, says) = (spec.function_id, spec.description);
            assert!(!says.contains("Human/console-only"), "{id}");
            assert_eq!(
                says.contains("Only a caller the gate's `deciders` names"),
                DECISION_IDS.contains(&id),
                "{id}"
            );
        }
    }

    #[test]
    fn a_blank_namespace_is_rejected() {
        assert!(validate_namespace(Some("")).is_err());
        assert!(validate_namespace(Some("  ")).is_err());
        assert!(validate_namespace(Some("laptop")).is_ok());
        assert!(validate_namespace(None).is_ok());
    }
}
