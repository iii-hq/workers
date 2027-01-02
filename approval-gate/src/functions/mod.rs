//! The `approval::*` functions. Each `<verb>.rs` holds a
//! `pub async fn handle(deps, req)` that the registration closure wraps;
//! tests call the same `handle` functions directly, so engine-free tests
//! exercise the exact production code path.

pub mod approve_always;
pub mod clear_grants;
pub mod clear_settings;
pub mod evaluate;
pub mod filesystem_access_watch;
pub mod gate;
pub mod get_pending;
pub mod get_settings;
pub mod let_through;
pub mod list_pending;
pub mod moves;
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
pub const RESOLVE_DESC: &str = "Apply a human decision to a held call: release it for execution (allow) or deliver a denial (deny). Human/console-only.";

pub const LIST_PENDING_ID: &str = "approval::list-pending";
pub const LIST_PENDING_DESC: &str = "The pending inbox across sessions, with tenancy filters; the catch-up path for notification workers after a restart.";

pub const GET_PENDING_ID: &str = "approval::get-pending";
pub const GET_PENDING_DESC: &str = "Read one pending record; null when resolved or unknown.";

pub const SET_MODE_ID: &str = "approval::set-mode";
pub const SET_MODE_DESC: &str =
    "Set the session's permission mode (manual / auto / full). Human/console-only.";

pub const CONFIRM_MOVE_ID: &str = "approval::confirm-move";
pub const CONFIRM_MOVE_DESC: &str =
    "Confirm a move to an agent that may ask less. Human/console-only.";

pub const CONFIRMED_MOVE_ID: &str = "approval::confirmed-move";
pub const CONFIRMED_MOVE_DESC: &str =
    "Read the confirmation for this chat and harness. With end set to true, take it once.";

pub const ADD_ALWAYS_ALLOW_ID: &str = "approval::add-always-allow";
pub const ADD_ALWAYS_ALLOW_DESC: &str =
    "Add a function to the session's auto-mode trust list (idempotent). Human/console-only.";

pub const REMOVE_ALWAYS_ALLOW_ID: &str = "approval::remove-always-allow";
pub const REMOVE_ALWAYS_ALLOW_DESC: &str = "Remove a function from the session's auto-mode trust list (no-op when absent). Human/console-only.";

pub const APPROVE_ALWAYS_ID: &str = "approval::approve-always";
pub const APPROVE_ALWAYS_DESC: &str =
    "Record a per-session 'approve always' grant (honoured in every mode). Human/console-only.";

pub const LET_THROUGH_ID: &str = "approval::let-through";
pub const LET_THROUGH_DESC: &str = "Say that the session's own limits do the asking there: a call that never, always_ask, the mode, the rules and the policy all left undecided is not held, while the harness says the session has limits. Human/console-only.";

pub const EVALUATE_ID: &str = "approval::evaluate";
pub const EVALUATE_DESC: &str = "Report what approval::gate WOULD decide for a function id (allow / deny / needs_approval) without deciding it: no pending record, no writes. Called by the harness before an agent observes a function with an ordinary function as the target, since an observer's target runs outside any turn and cannot ask a human.";

pub const GET_SETTINGS_ID: &str = "approval::get-settings";
pub const GET_SETTINGS_DESC: &str = "Read the session's effective settings (stored record or configuration defaults); never writes.";

pub const CLEAR_GRANTS_ID: &str = "approval::clear-grants";
pub const CLEAR_GRANTS_DESC: &str = "End what a person allowed for good in the session: its 'approve always' grants and the auto-mode trust they added. Keeps the mode and the seeded entries; no write when there is nothing to end. Called by the harness when the session goes to another agent.";

pub const CLEAR_SETTINGS_ID: &str = "approval::clear-settings";
pub const CLEAR_SETTINGS_DESC: &str =
    "Drop the session's stored settings record (revert to configuration defaults).";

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
    pub moves: moves::Moves,
    /// Hot-swappable config snapshot, sourced from the `configuration`
    /// worker and reloaded live (see [`crate::configuration`]).
    pub config: ConfigCell,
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
    RegisterFunction::new_async(move |req: Req| {
        let deps = deps.clone();
        let handler = handler.clone();
        async move { handler(deps, req).await.map_err(Error::from) }
    })
    .description(description)
}

// The chat's title and the question the person answered stay out of observers' copies.
const UNOBSERVED: [&str; 2] = [CONFIRM_MOVE_ID, CONFIRMED_MOVE_ID];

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
    let function = registration(deps, description, handler).observable(!UNOBSERVED.contains(&id));
    iii.register_function(id, function);
}

pub fn register_all(iii: &Arc<IIIClient>, deps: &Arc<Deps>) {
    iii.register_function(
        GATE_ID,
        registration(
            deps,
            GATE_DESC,
            |d, r| async move { gate::handle(&d, r).await },
        )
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
        CONFIRM_MOVE_ID,
        CONFIRM_MOVE_DESC,
        |d, r| async move { moves::confirm(&d, r).await },
    );
    register(
        iii,
        deps,
        CONFIRMED_MOVE_ID,
        CONFIRMED_MOVE_DESC,
        |d, r| async move { moves::confirmed(&d, r).await },
    );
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
        GET_SETTINGS_ID,
        GET_SETTINGS_DESC,
        |d, r| async move { get_settings::handle(&d, r).await },
    );
    register(
        iii,
        deps,
        CLEAR_GRANTS_ID,
        CLEAR_GRANTS_DESC,
        |d, r| async move { clear_grants::handle(&d, r).await },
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
        AlwaysAllowMutationRequest, ApproveAlwaysRequest, ClearGrantsRequest, ClearSettingsRequest,
        ClearSettingsResponse, ConfirmMoveRequest, ConfirmMoveResponse, ConfirmedMoveRequest,
        ConfirmedMoveResponse, EvaluateRequest, EvaluateResponse, EventAck, GetPendingRequest,
        GetPendingResponse, GetSettingsRequest, GetSettingsResponse, HookInput, HookOutput,
        LetThroughRequest, ListPendingRequest, ListPendingResponse, ResolveRequest,
        ResolveResponse, SetModeRequest, SettingsResponse,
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
        spec::<ConfirmMoveRequest, ConfirmMoveResponse>(CONFIRM_MOVE_ID, CONFIRM_MOVE_DESC),
        spec::<ConfirmedMoveRequest, ConfirmedMoveResponse>(CONFIRMED_MOVE_ID, CONFIRMED_MOVE_DESC),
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
        spec::<GetSettingsRequest, GetSettingsResponse>(GET_SETTINGS_ID, GET_SETTINGS_DESC),
        spec::<ClearGrantsRequest, SettingsResponse>(CLEAR_GRANTS_ID, CLEAR_GRANTS_DESC),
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
    use std::time::Duration;

    use iii_sdk::{Source, errors::Error};

    use super::{CONFIRM_MOVE_ID, CONFIRMED_MOVE_ID, validate_namespace};
    use crate::testkit::{BootOpts, with_stack};

    #[tokio::test(flavor = "multi_thread")]
    async fn neither_side_of_a_move_confirmation_can_be_observed() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            for id in [CONFIRM_MOVE_ID, CONFIRMED_MOVE_ID] {
                let observer = stack
                    .iii
                    .observe(Source::function(id), "recorder::on_created");
                let result = tokio::time::timeout(Duration::from_secs(10), observer.ready())
                    .await
                    .expect("the engine answered the observer");
                assert!(
                    matches!(&result, Err(Error::Remote { code, .. }) if code == "NOT_OBSERVABLE"),
                    "{id}: {result:?}"
                );
            }
        })
        .await;
    }

    #[test]
    fn a_blank_namespace_is_rejected() {
        assert!(validate_namespace(Some("")).is_err());
        assert!(validate_namespace(Some("  ")).is_err());
        assert!(validate_namespace(Some("laptop")).is_ok());
        assert!(validate_namespace(None).is_ok());
    }
}
