//! Wire-surface catalog for the `provider::github-copilot::*` functions —
//! the single source of truth for each function's id, registration
//! description, and schemars-derived request/response schemas.
//!
//! Golden-tested in `tests/schemas.rs`; keep in lockstep with
//! [`crate::register::register_provider`]. Schema generation MUST mirror
//! iii-sdk's internal `json_schema_for` (`SchemaSettings::draft07()` on the
//! handler's request/response types) so a catalog snapshot pins exactly what
//! registration emits.
//!
//! No `count_tokens` surface: the Copilot API exposes no tokenizer endpoint
//! and its models span several vendors' vocabularies — the router reports
//! `no_token_counter` and the harness falls back to its own estimate.

use llm_router::types::router::{
    ProviderAbortRequest, ProviderAbortResponse, ProviderReadyAck, ProviderStreamInput,
    ProviderStreamOutput, RefreshModelsRequest, RefreshModelsResponse, RouterReadyEvent,
};

use crate::login::{LoginPollRequest, LoginPollResponse, LoginStartRequest, LoginStartResponse};

pub const STREAM_ID: &str = "provider::github-copilot::stream";
pub const STREAM_DESC: &str = "Stream a GitHub Copilot chat completion: exchange the GitHub credential for a \
     Copilot bearer, call the Chat Completions API, and relay AssistantMessageEvent \
     frames to writer_ref.";

pub const ABORT_ID: &str = "provider::github-copilot::abort";
pub const ABORT_DESC: &str = "Cancel the in-flight upstream stream for a request_id \
     (router::abort fan-out), stopping billed generation immediately.";

pub const REFRESH_MODELS_ID: &str = "provider::github-copilot::refresh_models";
pub const REFRESH_MODELS_DESC: &str = "Refresh the Copilot catalog slice from GET /models — ids, windows, and \
     capability flags come from the live listing the subscription enables — and \
     reconcile it through the router; returns the model count written.";

pub const ON_ROUTER_READY_ID: &str = "provider::github-copilot::on_router_ready";
pub const ON_ROUTER_READY_DESC: &str = "Internal: re-declares this provider and refreshes its catalog on every router::on-ready event.";

pub const LOGIN_START_ID: &str = "provider::github-copilot::login::start";
pub const LOGIN_START_DESC: &str = "Begin the GitHub device-flow sign-in: returns the user_code to enter at the \
     verification URL plus the device_code for login::poll. Operator-only.";

pub const LOGIN_POLL_ID: &str = "provider::github-copilot::login::poll";
pub const LOGIN_POLL_DESC: &str = "Complete the device-flow sign-in: exchanges the device_code once the operator \
     has entered the user_code; on success the GitHub credential is stored and \
     discovery runs. Returns ok | pending | expired | denied.";

pub const AUTH_STATUS_ID: &str = "provider::github-copilot::auth::status";
pub const AUTH_STATUS_DESC: &str = "Who is signed in to GitHub Copilot: signed_in, the GitHub login, its public \
     email and the Copilot plan. Never returns a token.";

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
/// `tests/schemas.rs`; keep in lockstep with `register::register_provider`.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<ProviderStreamInput, ProviderStreamOutput>(STREAM_ID, STREAM_DESC),
        spec::<ProviderAbortRequest, ProviderAbortResponse>(ABORT_ID, ABORT_DESC),
        spec::<RefreshModelsRequest, RefreshModelsResponse>(REFRESH_MODELS_ID, REFRESH_MODELS_DESC),
        spec::<RouterReadyEvent, ProviderReadyAck>(ON_ROUTER_READY_ID, ON_ROUTER_READY_DESC),
        spec::<LoginStartRequest, LoginStartResponse>(LOGIN_START_ID, LOGIN_START_DESC),
        spec::<LoginPollRequest, LoginPollResponse>(LOGIN_POLL_ID, LOGIN_POLL_DESC),
        spec::<crate::profile::AuthStatusRequest, crate::profile::AuthStatusResponse>(
            AUTH_STATUS_ID,
            AUTH_STATUS_DESC,
        ),
    ]
}

/// Inputs published by the stream function for Chat Completions.
/// The tests in `wire/messages.rs` hold this list to the wire mapping.
/// Only user messages carry images. Function results lose them, so this
/// route cannot promise inline images across the conversation.
pub const INPUTS: &[llm_router::types::inputs::InputMapping] = {
    use llm_router::types::inputs::{InputKind, InputMapping, InputTransport};
    &[InputMapping::new(
        "chat_completions",
        InputKind::Text,
        InputTransport::Inline,
    )]
};
