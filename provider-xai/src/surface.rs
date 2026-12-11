//! Wire-surface catalog for the `provider::xai::*` functions — the single
//! source of truth for each function's id, registration description, and
//! schemars-derived request/response schemas.
//!
//! Golden-tested in `tests/schemas.rs`; keep in lockstep with
//! [`crate::register::register_provider`]. Schema generation MUST mirror
//! iii-sdk's internal `json_schema_for` (`SchemaSettings::draft07()` on the
//! handler's request/response types) so a catalog snapshot pins exactly what
//! registration emits.

use llm_router::types::router::{
    DiscoveryRefreshResponse, ProviderAbortRequest, ProviderAbortResponse, ProviderReadyAck,
    ProviderStreamInput, ProviderStreamOutput, RefreshModelsRequest, RouterReadyEvent,
};

pub const STREAM_ID: &str = "provider::xai::stream";
pub const STREAM_DESC: &str = "Stream an xAI chat completion: resolve credentials, call the \
     upstream Chat Completions API, and relay AssistantMessageEvent frames to writer_ref.";

pub const ABORT_ID: &str = "provider::xai::abort";
pub const ABORT_DESC: &str = "Cancel the in-flight upstream stream for a request_id \
     (router::abort fan-out), stopping billed generation immediately.";

pub const REFRESH_MODELS_ID: &str = "provider::xai::refresh_models";
pub const REFRESH_MODELS_DESC: &str = "Refresh the xAI catalog slice from GET /v1/models and \
     reconcile it through the router; returns ok, retained model count and safe discovery outcome.";

pub const COUNT_TOKENS_ID: &str = "provider::xai::count_tokens";
pub const COUNT_TOKENS_DESC: &str = "Count prompt tokens for {model, system_prompt?, tools?, messages, thinking_level?, response_format?, tool_choice?} with Grok's tokenizer upstream plus xAI's measured prompt overhead; never runs the model and costs nothing.";

pub const ON_ROUTER_READY_ID: &str = "provider::xai::on_router_ready";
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
        spec::<RefreshModelsRequest, DiscoveryRefreshResponse>(
            REFRESH_MODELS_ID,
            REFRESH_MODELS_DESC,
        ),
        spec::<RouterReadyEvent, ProviderReadyAck>(ON_ROUTER_READY_ID, ON_ROUTER_READY_DESC),
        spec::<crate::count_tokens::CountTokensRequest, crate::count_tokens::CountTokensResponse>(
            COUNT_TOKENS_ID,
            COUNT_TOKENS_DESC,
        ),
    ]
}

/// The inputs this build maps onto the vendor's wire, published in the
/// stream function's registration metadata (`llm_router::provider_scaffold::inputs`).
/// Matches the Chat Completions mapping (`wire/messages.rs`); the tests there
/// hold it to that mapping. Images are declared on Chat Completions only: the
/// Responses body reuses the Chat Completions image part, which nothing shows
/// `/v1/responses` accepts.
pub const INPUTS: &[llm_router::types::inputs::InputMapping] = {
    use llm_router::types::inputs::{InputKind, InputMapping, InputTransport};
    &[
        InputMapping::new("chat_completions", InputKind::Text, InputTransport::Inline),
        InputMapping::new("chat_completions", InputKind::Image, InputTransport::Inline),
        InputMapping::new("responses", InputKind::Text, InputTransport::Inline),
    ]
};
