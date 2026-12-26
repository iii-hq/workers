//! Wire-surface catalog for the `provider::opencode_go::*` functions — the single
//! source of truth for each function's id, registration description, and
//! schemars-derived request/response schemas.
//!
//! Golden-tested in `tests/schemas.rs`; keep in lockstep with
//! [`crate::register::register_provider`]. Schema generation MUST mirror
//! iii-sdk's internal `json_schema_for` (`SchemaSettings::draft07()` on the
//! handler's request/response types) so a catalog snapshot pins exactly what
//! registration emits.

use llm_router::types::router::{
    ProviderAbortRequest, ProviderAbortResponse, ProviderReadyAck, ProviderStreamInput,
    ProviderStreamOutput, RefreshModelsRequest, RefreshModelsResponse, RouterReadyEvent,
};

pub const STREAM_ID: &str = "provider::opencode_go::stream";
pub const STREAM_DESC: &str = "Stream an OpenCode Go response: resolve credentials, call the configured \
     Chat Completions endpoint, and relay AssistantMessageEvent frames to writer_ref.";

pub const ABORT_ID: &str = "provider::opencode_go::abort";
pub const ABORT_DESC: &str = "Cancel the in-flight upstream stream for a request_id \
     (router::abort fan-out), stopping billed generation immediately.";

pub const REFRESH_MODELS_ID: &str = "provider::opencode_go::refresh_models";
pub const REFRESH_MODELS_DESC: &str = "Refresh the OpenCode Go catalog slice from GET /v1/models and \
     reconcile it through the router; returns the model count written.";

pub const COUNT_TOKENS_ID: &str = "provider::opencode_go::count_tokens";
pub const COUNT_TOKENS_DESC: &str = "Count prompt tokens for {model, system_prompt?, tools?, messages, thinking_level?, \
     response_format?} locally with each model family's own published vocabulary; never runs \
     the model and costs nothing.";

pub const ON_ROUTER_READY_ID: &str = "provider::opencode_go::on_router_ready";
pub const ON_ROUTER_READY_DESC: &str = "Internal: re-declares this provider and refreshes its catalog on every router::on-ready event.";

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
        spec::<crate::count_tokens::CountTokensRequest, crate::count_tokens::CountTokensResponse>(
            COUNT_TOKENS_ID,
            COUNT_TOKENS_DESC,
        ),
        spec::<RouterReadyEvent, ProviderReadyAck>(ON_ROUTER_READY_ID, ON_ROUTER_READY_DESC),
    ]
}

/// Inputs published by the stream function for Chat Completions.
/// The tests in `wire/messages.rs` hold this list to the wire mapping.
/// OpenCode serves every text model on Chat Completions
/// (<https://opencode.ai/docs/console/gateways/>), and models.dev records a
/// live PNG check on Go (`providers/opencode-go/models/glm-5.4.toml`).
pub const INPUTS: &[llm_router::types::inputs::InputMapping] = {
    use llm_router::types::inputs::{InputKind, InputMapping, InputTransport};
    &[
        InputMapping::new("chat_completions", InputKind::Text, InputTransport::Inline),
        InputMapping::new("chat_completions", InputKind::Image, InputTransport::Inline),
    ]
};
