//! The `provider::xai::stream` iii function (spec § Provider stream
//! contract): write AssistantMessageEvent frames as JSON text messages into
//! the router-owned channel, terminal done/error last, then close.
use crate::config::config_from_resolve;
use crate::configuration::ConfigCell;
use crate::errors::classify_bus_error;
use crate::reasoning::{is_reasoning_model, reasoning_effort_for};
use crate::request::{BodyArgs, PRIORITY_TIER, build_body, build_headers};
use crate::responses::{
    ResponsesUpstreamArgs, build_responses_body, responses_url, spawn_responses_upstream,
};
use crate::sse::synthetic_error_event;
use crate::upstream::{UpstreamArgs, spawn_upstream};
use crate::{router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::channels::open_sink;
use llm_router::chat::relay::FrameSink;
use llm_router::chat::speed::{FAST, FastRequest, SpeedDecision, StandardFallback, decide_speed};
use llm_router::provider_scaffold::aborts::{AbortGuard, StreamAborts};
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::provider_scaffold::cache::derive_affinity_id;
use llm_router::provider_scaffold::http::require_local;
use llm_router::provider_scaffold::pump::{PING_INTERVAL, pump, pump_abortable, send_event};
use llm_router::types::events::{AssistantMessageEvent, ErrorKind};
use llm_router::types::router::{
    PromptCacheIntent, ProviderStreamInput, ProviderStreamOutput, ToolChoice,
};
use tokio::sync::{mpsc, watch};

/// Body cache key for the Responses path: the shared profile surface when the
/// router named one (every session on the same frozen prefix lands on one
/// cache shard), else the session affinity. The `x-grok-conv-id` header
/// always stays the session.
fn resolve_prompt_cache_key(
    cache_intent: Option<&PromptCacheIntent>,
    affinity_id: Option<&str>,
) -> Option<String> {
    cache_intent
        .and_then(|intent| derive_affinity_id(&intent.surface_digest))
        .or_else(|| affinity_id.map(str::to_string))
}

pub fn make_stream(
    iii: IIIClient,
    http: reqwest::Client,
    cell: ConfigCell,
    cache: ScaffoldCache,
    aborts: StreamAborts,
) -> impl Fn(ProviderStreamInput) -> BoxFuture<'static, Result<ProviderStreamOutput, Error>>
+ Send
+ Sync
+ 'static {
    move |input: ProviderStreamInput| {
        let (iii, http, cell, cache, aborts) = (
            iii.clone(),
            http.clone(),
            cell.clone(),
            cache.clone(),
            aborts.clone(),
        );
        Box::pin(async move {
            // Register BEFORE the first await: an abort landing while the sink
            // opens must latch, not hit an unknown id. The RAII guard
            // deregisters on every exit — early returns and an executor
            // cancelling this future mid-await alike.
            let abort_reg = input
                .resolution_key
                .as_ref()
                .map(|rid| aborts.register(rid));
            let wc = { cell.read().await.clone() };
            refuse_unappliable_tool_choice(&wc, &input)?;
            let sink = open_sink(&iii, &input.writer_ref).await?;
            run_stream_call(
                &iii,
                http,
                &cache,
                abort_reg.as_ref(),
                &wc,
                input,
                sink.as_ref(),
            )
            .await;
            sink.close();
            // ProviderStreamOutput (spec § stream contract)
            Ok(ProviderStreamOutput { ok: true })
        })
    }
}

/// Pump the upstream, abortable via `provider::xai::abort` while it's live.
/// Takes a receiver cloned from the call's `AbortGuard`, whose Drop in
/// `make_stream` deregisters the entry. Returns the pump's terminal
/// `ErrorKind`.
async fn pump_stream(
    rx: mpsc::Receiver<AssistantMessageEvent>,
    sink: &dyn FrameSink,
    abort_rx: Option<watch::Receiver<bool>>,
) -> Option<ErrorKind> {
    match abort_rx {
        Some(abort_rx) => pump_abortable(rx, sink, PING_INTERVAL, abort_rx).await,
        None => pump(rx, sink, PING_INTERVAL).await,
    }
}

pub(crate) fn uses_responses_agent_tools(
    config: &crate::config::WorkerConfig,
    has_client_functions: bool,
) -> bool {
    config.tools_enabled && !config.tool_sources.is_empty() && !has_client_functions
}

/// A `tool_choice` the Agent Tools path cannot apply is refused before the
/// sink opens or anything is sent. The path is taken only without client
/// functions, so `auto` changes nothing there; any other choice would have
/// to steer the server-side tools, which the Responses request cannot do,
/// and sending the turn anyway would let a `none` turn use them.
fn refuse_unappliable_tool_choice(
    wc: &crate::config::WorkerConfig,
    input: &ProviderStreamInput,
) -> Result<(), Error> {
    let has_client_functions = input.tools.as_ref().is_some_and(|tools| !tools.is_empty());
    refuse_unappliable_choice(wc, has_client_functions, input.tool_choice.as_ref())
}

/// [`refuse_unappliable_tool_choice`] for any request, the token count's too:
/// a count of a turn the stream would refuse is refused the same way.
pub(crate) fn refuse_unappliable_choice(
    wc: &crate::config::WorkerConfig,
    has_client_functions: bool,
    choice: Option<&ToolChoice>,
) -> Result<(), Error> {
    let forced_or_forbidden = choice.is_some_and(|choice| *choice != ToolChoice::AUTO);
    if forced_or_forbidden && uses_responses_agent_tools(wc, has_client_functions) {
        return Err(crate::errors::invalid_request(
            "tool_choice cannot be applied on the xAI Agent Tools path (server-side tools with no client functions): send tool_choice auto, or turn the worker's Agent Tools off",
        ));
    }
    Ok(())
}

/// Report-and-continue: the Responses path carries server-side tools, but
/// not the Chat Completions per-request controls.
fn agent_tools_warnings(input: &ProviderStreamInput) -> Vec<String> {
    let mut warnings = Vec::new();
    if input.response_format.is_some() {
        warnings.push("response_format is not applied on the xAI Agent Tools path".to_string());
    }
    if input.thinking_level.is_some() {
        warnings.push("thinking_level is not applied on the xAI Agent Tools path".to_string());
    }
    if matches!(
        decide_speed(
            input.provider_options.as_ref(),
            &input.model,
            None,
            |speed| speed == FAST
        ),
        SpeedDecision::Route(_)
    ) {
        warnings.push(
            "fast mode is not applied on the xAI Agent Tools path; ran at standard speed"
                .to_string(),
        );
    }
    warnings
}

async fn run_stream_call(
    iii: &IIIClient,
    http: reqwest::Client,
    cache: &ScaffoldCache,
    abort_reg: Option<&AbortGuard>,
    wc: &crate::config::WorkerConfig,
    input: ProviderStreamInput,
    sink: &dyn FrameSink,
) {
    let model = input.model.clone();
    let mut warnings = Vec::new();

    // Token + resolve are cached (ScaffoldCache): zero engine round trips
    // on the hot path within the TTL. An auth-classified resolve failure
    // drops the cache so the next attempt re-resolves fresh — retrying
    // stays the router's job.
    let token = cache.load_token(iii, state::STATE_SCOPE).await;
    let resolved = match cache
        .resolve(
            iii,
            crate::PROVIDER_ID,
            token.as_deref(),
            Some(crate::register::CREDENTIAL_ENV_VAR),
        )
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let kind = classify_bus_error(&e);
            if kind == ErrorKind::AuthExpired {
                cache.invalidate();
            }
            let _ = send_event(
                sink,
                &synthetic_error_event(
                    &format!("router::provider::resolve failed: {e}"),
                    &model,
                    kind,
                ),
            );
            return;
        }
    };
    let cfg = match config_from_resolve(&model, input.max_output_tokens, &resolved) {
        Ok(c) => c,
        Err(e) => {
            let _ = send_event(
                sink,
                &synthetic_error_event(&e.to_string(), &model, ErrorKind::Permanent),
            );
            return;
        }
    };
    if let Err(refused) = require_local(input.local_only, &cfg.api_url) {
        let _ = send_event(
            sink,
            &synthetic_error_event(&refused, &model, ErrorKind::Permanent),
        );
        return;
    }
    let affinity_id = input.session_id.as_deref().and_then(derive_affinity_id);
    let prompt_cache_key =
        resolve_prompt_cache_key(input.cache_intent.as_ref(), affinity_id.as_deref());
    let has_client_functions = input.tools.as_ref().is_some_and(|tools| !tools.is_empty());

    // Agent Tools are a server-tool-only path. Client function calls retain
    // Chat Completions so their tool definitions are forwarded intact.
    if uses_responses_agent_tools(wc, has_client_functions) {
        warnings.extend(agent_tools_warnings(&input));
        let system_prompt = input.system_prompt.clone().unwrap_or_default();
        let tool_types: Vec<String> = wc
            .tool_sources
            .iter()
            .map(|t| t.as_type().to_string())
            .collect();
        let body = build_responses_body(
            &cfg.model,
            &system_prompt,
            &input.messages,
            &tool_types,
            cfg.max_tokens,
            prompt_cache_key.as_deref(),
        );
        let headers = build_headers(&cfg, None);
        // Aborted while we were setting up — never start the upstream request.
        if abort_reg.is_some_and(|g| g.is_fired()) {
            return;
        }
        let rx = spawn_responses_upstream(
            http,
            ResponsesUpstreamArgs {
                api_url: responses_url(&cfg.api_url),
                model,
                body,
                headers,
                warnings,
            },
        );
        // An upstream auth terminal means the cached credential was rotated
        // out from under us: drop the cache so the next attempt re-resolves.
        if pump_stream(rx, sink, abort_reg.map(|g| g.watch())).await == Some(ErrorKind::AuthExpired)
        {
            cache.invalidate();
        }
        return;
    }

    // model_meta is a hint, never source of truth (spec): absent → the
    // catalog is authoritative → curated snapshot as a last resort.
    let model_meta = match input.model_meta {
        Some(m) => Some(m),
        None => router_client::models_get(iii, &model).await,
    };
    let reasoning_effort = if is_reasoning_model(
        &model,
        model_meta.as_ref().and_then(|m| m.supports_thinking),
    ) {
        let effort = reasoning_effort_for(input.thinking_level, &model);
        if input.thinking_level.is_some() && effort.is_none() {
            // Report-and-continue: the family takes no effort param
            // (o1/chat-tuned) — the request still succeeds at the default.
            warnings.push(format!(
                "thinking_level ignored: {model} does not accept reasoning_effort"
            ));
        }
        effort
    } else {
        if input.thinking_level.is_some() {
            warnings.push(format!(
                "thinking_level ignored: {model} is not a reasoning model"
            ));
        }
        None
    };

    let fast = match decide_speed(
        input.provider_options.as_ref(),
        &model,
        model_meta.as_ref(),
        |speed| speed == FAST,
    ) {
        SpeedDecision::Standard => None,
        SpeedDecision::Route(speed) => Some(FastRequest::new(
            model_meta
                .as_ref()
                .and_then(|m| m.speed_tier(&speed))
                .and_then(|tier| tier.pricing.clone()),
        )),
        SpeedDecision::Unsupported { warning } => {
            warnings.push(warning);
            None
        }
    };
    let body = build_body(&BodyArgs {
        model: cfg.model.clone(),
        max_tokens: cfg.max_tokens,
        system_prompt: input.system_prompt.unwrap_or_default(),
        messages: input.messages,
        tools: input.tools.unwrap_or_default(),
        tool_choice: input.tool_choice,
        reasoning_effort,
        response_format: input.response_format,
        service_tier: fast.as_ref().map(|_| PRIORITY_TIER),
    });
    let standard_fallback = fast
        .as_ref()
        .and_then(|_| StandardFallback::without(&body, "service_tier", FAST));
    let headers = build_headers(&cfg, affinity_id.as_deref());

    // Aborted while we were setting up — never start the upstream request.
    if abort_reg.is_some_and(|g| g.is_fired()) {
        return;
    }
    let rx = spawn_upstream(
        http,
        UpstreamArgs {
            api_url: cfg.api_url.clone(),
            model,
            body,
            headers,
            warnings,
            fast,
            standard_fallback,
        },
    );
    // An upstream auth terminal means the cached credential was rotated
    // out from under us: drop the cache so the next attempt re-resolves.
    if pump_stream(rx, sink, abort_reg.map(|g| g.watch())).await == Some(ErrorKind::AuthExpired) {
        cache.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ToolSource, WorkerConfig};

    #[test]
    fn responses_cache_key_prefers_the_shared_surface_over_the_session() {
        let intent = PromptCacheIntent {
            surface_digest: "sha256:abc".into(),
        };
        assert_eq!(
            resolve_prompt_cache_key(Some(&intent), Some("session-uuid")),
            derive_affinity_id("sha256:abc")
        );
        assert_eq!(
            resolve_prompt_cache_key(None, Some("session-uuid")).as_deref(),
            Some("session-uuid")
        );
        assert_eq!(resolve_prompt_cache_key(None, None), None);
    }

    /// A `tool_choice` other than `auto` on the Agent Tools path is refused by
    /// the stream function itself, before its sink opens or anything is sent;
    /// off that path, or with `auto`, the turn goes on.
    #[tokio::test]
    async fn the_agent_tools_path_refuses_a_tool_choice_before_the_sink_opens() {
        let input = |extra: serde_json::Value| -> ProviderStreamInput {
            let mut input = serde_json::json!({
                "writer_ref": { "channel_id": "c", "access_key": "k", "direction": "write" },
                "model": "grok-4",
                "messages": [],
            });
            input
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            serde_json::from_value(input).unwrap()
        };
        let agent_tools = WorkerConfig {
            tools_enabled: true,
            tool_sources: vec![ToolSource::XSearch],
        };
        let iii = iii_sdk::register_worker("ws://127.0.0.1:0", iii_sdk::InitOptions::default());
        let stream = make_stream(
            iii,
            reqwest::Client::new(),
            std::sync::Arc::new(tokio::sync::RwLock::new(std::sync::Arc::new(
                agent_tools.clone(),
            ))),
            ScaffoldCache::new(),
            StreamAborts::new(),
        );
        // Bounded: without the refusal the stream would go on to open its sink
        // against an engine that is not there.
        let answer = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            stream(input(serde_json::json!({ "tool_choice": "none" }))),
        )
        .await
        .expect("refused before the sink opens, not left waiting");
        match answer {
            Err(Error::Remote { code, message, .. }) => {
                assert_eq!(code, "provider/invalid_request");
                assert!(message.contains("tool_choice"), "{message}");
            }
            other => panic!("expected provider/invalid_request, got {other:?}"),
        }

        let refused = |config: &WorkerConfig, extra| {
            refuse_unappliable_tool_choice(config, &input(extra)).is_err()
        };
        assert!(refused(
            &agent_tools,
            serde_json::json!({ "tool_choice": "none" })
        ));
        assert!(!refused(&agent_tools, serde_json::json!({})));
        assert!(!refused(
            &agent_tools,
            serde_json::json!({ "tool_choice": "auto" })
        ));
        // With client functions the turn takes Chat Completions, which applies it.
        assert!(!refused(
            &agent_tools,
            serde_json::json!({
                "tool_choice": "none",
                "tools": [{ "name": "todo::add", "description": "d", "parameters": { "type": "object" } }],
            })
        ));
        let chat_only = WorkerConfig {
            tools_enabled: false,
            tool_sources: vec![],
        };
        assert!(!refused(
            &chat_only,
            serde_json::json!({ "tool_choice": "none" })
        ));
    }

    #[test]
    fn client_functions_force_chat_while_server_tool_only_calls_use_responses() {
        let agent_tools = WorkerConfig {
            tools_enabled: true,
            tool_sources: vec![ToolSource::XSearch],
        };
        assert!(uses_responses_agent_tools(&agent_tools, false));
        assert!(!uses_responses_agent_tools(&agent_tools, true));
    }
}
