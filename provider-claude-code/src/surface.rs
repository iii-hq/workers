//! Wire-surface catalog for the `provider::claude-code::*` functions — the single
//! source of truth for each function's id, registration description, and
//! schemars-derived request/response schemas.
//!
//! Golden-tested in `tests/schemas.rs`; keep in lockstep with
//! [`crate::register::register_provider`]. Schema generation MUST mirror
//! iii-sdk's internal `json_schema_for` (`SchemaSettings::draft07()` on the
//! handler's request/response types) so a catalog snapshot pins exactly what
//! registration emits.

use crate::install::{InstallRequest, InstallStatus};
use llm_router::types::router::{
    ProviderAbortRequest, ProviderAbortResponse, ProviderReadyAck, ProviderStreamInput,
    ProviderStreamOutput, RefreshModelsRequest, RefreshModelsResponse, RouterReadyEvent,
};

pub const STREAM_ID: &str = "provider::claude-code::stream";
pub const STREAM_DESC: &str = "Stream a Claude (subscription) chat completion: resolve credentials, call the \
     upstream Messages API, and relay AssistantMessageEvent frames to writer_ref.";

pub const AUTH_STATUS_ID: &str = "provider::claude-code::auth::status";
pub const AUTH_STATUS_DESC: &str = "Read who the Claude Code sign-in belongs to (email, \
     organization, plan) from Claude Code's local config. Never returns tokens.";

pub const ABORT_ID: &str = "provider::claude-code::abort";
pub const ABORT_DESC: &str = "Cancel the in-flight upstream stream for a request_id \
     (router::abort fan-out), stopping billed generation immediately.";

pub const REFRESH_MODELS_ID: &str = "provider::claude-code::refresh_models";
pub const REFRESH_MODELS_DESC: &str = "Refresh the Claude Code catalog slice from the upstream models \
     endpoint and reconcile it through the router; returns the model count written.";

pub const ON_ROUTER_READY_ID: &str = "provider::claude-code::on_router_ready";
pub const ON_ROUTER_READY_DESC: &str = "Internal: re-declares this provider and refreshes its catalog on every router::on-ready event.";

pub const COUNT_TOKENS_ID: &str = "provider::claude-code::count_tokens";
pub const COUNT_TOKENS_DESC: &str = "Count prompt tokens for {model, system_prompt?, tools?, thinking_level?, messages} via \
     the upstream count_tokens metering endpoint with the Claude Code subscription OAuth \
     token; never runs the model and costs nothing.";

pub const INSTALL_ID: &str = "provider::claude-code::install";
pub const INSTALL_DESC: &str = "Install the Claude Code CLI on this computer, in the background, and answer at once: \
     Anthropic's own installer (https://claude.ai/install.sh), which puts it at \
     ~/.local/bin/claude with no sudo and no Node.js. A claude that is already there is the \
     answer, and nothing is downloaded. Starting during a run joins it. Observe \
     provider::claude-code::install::on-changed to follow it to its end.";

pub const INSTALL_STATUS_ID: &str = "provider::claude-code::install::status";
pub const INSTALL_STATUS_DESC: &str = "Where provider::claude-code::install is: idle (nothing ran since the worker started), \
     running with when it began, succeeded with the path and version, or failed with one \
     sentence and the installer's last lines. For one read: to follow an install, observe \
     provider::claude-code::install::on-changed.";

pub const INSTALL_ON_CHANGED_ID: &str = "provider::claude-code::install::on-changed";
pub const INSTALL_ON_CHANGED_DESC: &str = "The status of provider::claude-code::install, each time it changes: running when an \
     install starts, then succeeded or failed when it ends (a run that ends at once may give only \
     its end). Observe it to follow an install: a new observer is also sent the current status. \
     Calls arrive in no sure order, so confirm an end with provider::claude-code::install::status. \
     Only this worker calls it. Takes no args.";

/// One function's complete agent-facing wire surface: id, registration
/// description, and the schemars-derived request/response schemas.
pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

fn schema_of<T: schemars::JsonSchema>() -> schemars::schema::RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

pub(crate) fn spec<Req, Resp>(function_id: &'static str, description: &'static str) -> FunctionSpec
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
/// `tests/schemas.rs`; keep in lockstep with `register::register_provider`,
/// then `register::register_install`.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<ProviderStreamInput, ProviderStreamOutput>(STREAM_ID, STREAM_DESC),
        spec::<ProviderAbortRequest, ProviderAbortResponse>(ABORT_ID, ABORT_DESC),
        spec::<RefreshModelsRequest, RefreshModelsResponse>(REFRESH_MODELS_ID, REFRESH_MODELS_DESC),
        spec::<RouterReadyEvent, ProviderReadyAck>(ON_ROUTER_READY_ID, ON_ROUTER_READY_DESC),
        spec::<crate::count_tokens::CountTokensRequest, crate::count_tokens::CountTokensResponse>(
            COUNT_TOKENS_ID,
            COUNT_TOKENS_DESC,
        ),
        spec::<crate::profile::AuthStatusRequest, crate::profile::AuthStatusResponse>(
            AUTH_STATUS_ID,
            AUTH_STATUS_DESC,
        ),
        spec::<InstallRequest, InstallStatus>(INSTALL_ID, INSTALL_DESC),
        spec::<InstallRequest, InstallStatus>(INSTALL_STATUS_ID, INSTALL_STATUS_DESC),
        spec::<InstallStatus, InstallStatus>(INSTALL_ON_CHANGED_ID, INSTALL_ON_CHANGED_DESC),
    ]
}

/// Inputs published by the stream function for Messages.
/// The tests in `wire/messages.rs` hold this list to the wire mapping.
pub const INPUTS: &[llm_router::types::inputs::InputMapping] = {
    use llm_router::types::inputs::{InputKind, InputMapping, InputTransport};
    &[
        InputMapping::new("messages", InputKind::Text, InputTransport::Inline),
        InputMapping::new("messages", InputKind::Image, InputTransport::Inline),
    ]
};
