//! The `provider::openai::stream` iii function (spec § Provider stream
//! contract): write AssistantMessageEvent frames as JSON text messages into
//! the router-owned channel, terminal done/error last, then close.
use crate::config::{ApiMode, config_from_resolve};
use crate::errors::classify_bus_error;
use crate::reasoning::{is_reasoning_model, reasoning_effort_for};
use crate::request::{
    BodyArgs, PRIORITY_TIER, build_body, build_headers, cache_retention, is_official_endpoint,
    supports_explicit_cache_breakpoints, supports_extended_cache_retention,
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
use llm_router::provider_scaffold::http::require_local_beyond_relays;
use llm_router::provider_scaffold::pump::{PING_INTERVAL, pump, pump_abortable, send_event};
use llm_router::types::events::ErrorKind;
use llm_router::types::router::{PromptCacheIntent, ProviderStreamInput, ProviderStreamOutput};

fn compatible_reasoning_effort(
    api_mode: ApiMode,
    model: &str,
    has_tools: bool,
    effort: Option<&'static str>,
) -> (Option<&'static str>, bool) {
    let needs_luna_guard = api_mode == ApiMode::ChatCompletions
        && has_tools
        && model.to_ascii_lowercase().contains("luna")
        && effort != Some("none");
    if needs_luna_guard {
        (Some("none"), true)
    } else {
        (effort, false)
    }
}

/// Body cache key: a caller override, else the shared profile surface (every
/// session on the same frozen prefix routes to one cache shard), else the
/// session itself.
fn resolve_prompt_cache_key(
    provider_options: Option<&serde_json::Value>,
    cache_intent: Option<&PromptCacheIntent>,
    session_id: Option<&str>,
) -> Option<String> {
    provider_options
        .and_then(|options| options.get("prompt_cache_key"))
        .and_then(serde_json::Value::as_str)
        .filter(|key| !key.trim().is_empty())
        .map(str::to_string)
        .or_else(|| cache_intent.and_then(|intent| derive_affinity_id(&intent.surface_digest)))
        .or_else(|| session_id.and_then(derive_affinity_id))
}

/// The clients a stream call picks from.
#[derive(Clone)]
pub struct Clients {
    pub usual: reqwest::Client,
    /// For a request with audio: an answer that points to another address is
    /// an error, so a recording goes to the address checked and no other.
    pub no_redirect: reqwest::Client,
}

pub fn make_stream(
    iii: IIIClient,
    http: Clients,
    cache: ScaffoldCache,
    aborts: StreamAborts,
) -> impl Fn(ProviderStreamInput) -> BoxFuture<'static, Result<ProviderStreamOutput, Error>>
+ Send
+ Sync
+ 'static {
    move |input: ProviderStreamInput| {
        let (iii, http, cache, aborts) = (iii.clone(), http.clone(), cache.clone(), aborts.clone());
        Box::pin(async move {
            // Register BEFORE the first await: an abort landing while the sink
            // opens must latch, not hit an unknown id. The RAII guard
            // deregisters on every exit — early returns and an executor
            // cancelling this future mid-await alike.
            let abort_reg = input
                .resolution_key
                .as_ref()
                .map(|rid| aborts.register(rid));
            let sink = open_sink(&iii, &input.writer_ref).await?;
            run_stream_call(&iii, http, &cache, abort_reg.as_ref(), input, sink.as_ref()).await;
            sink.close();
            // ProviderStreamOutput (spec § stream contract)
            Ok(ProviderStreamOutput { ok: true })
        })
    }
}

async fn run_stream_call(
    iii: &IIIClient,
    http: Clients,
    cache: &ScaffoldCache,
    abort_reg: Option<&AbortGuard>,
    input: ProviderStreamInput,
    sink: &dyn FrameSink,
) {
    let model = input.model.clone();
    let mut warnings = Vec::new();

    // Token + resolve are cached (ScaffoldCache): zero engine round trips
    // on the hot path within the TTL; a resolve error is never cached, and
    // retrying stays the router's job. An upstream auth terminal still drops
    // the cache (end of this function).
    let token = cache.load_token(iii, state::STATE_SCOPE).await;
    // A request with audio, or one that must stay on this machine, asks the
    // router itself: what `relay_urls` lists now decides where it may go.
    let holds_audio = crate::audio::is_held(&input.messages);
    let resolving = if holds_audio || input.local_only {
        router_client::resolve_with_relays(iii, token.as_deref()).await
    } else {
        cache
            .resolve(
                iii,
                crate::PROVIDER_ID,
                token.as_deref(),
                Some(crate::register::CREDENTIAL_ENV_VAR),
            )
            .await
            .map(|resolved| (resolved, Vec::new()))
    };
    let (resolved, relay_urls) = match resolving {
        Ok(r) => r,
        Err(e) => {
            let _ = send_event(
                sink,
                &synthetic_error_event(
                    &format!("router::provider::resolve failed: {e}"),
                    &model,
                    classify_bus_error(&e),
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
    if let Err(refused) = require_local_beyond_relays(input.local_only, &cfg.api_url, &relay_urls) {
        let _ = send_event(
            sink,
            &synthetic_error_event(&refused, &model, ErrorKind::Permanent),
        );
        return;
    }

    // The registration guard passes audio whatever the route; only here is
    // the configured route known.
    if let Some(refused) = crate::audio::refusal(&input.messages, &cfg, &relay_urls) {
        let _ = send_event(
            sink,
            &synthetic_error_event(&refused, &model, ErrorKind::Permanent),
        );
        return;
    }

    // model_meta is a hint, never source of truth (spec): absent → the
    // catalog is authoritative → curated snapshot as a last resort.
    let model_meta = match input.model_meta {
        Some(m) => Some(m),
        None => router_client::models_get(iii, &model).await,
    };
    let mut reasoning_effort = if is_reasoning_model(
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

    // Fast mode = priority processing, on api.openai.com only (a compatible
    // gateway may reject `service_tier`), for models that price it.
    let official = is_official_endpoint(&cfg.api_url);
    let fast = match decide_speed(
        input.provider_options.as_ref(),
        &model,
        model_meta.as_ref().filter(|_| official),
        |speed| speed == FAST && official && crate::curated::supports_fast(&model),
    ) {
        SpeedDecision::Standard => None,
        SpeedDecision::Route(speed) => {
            // The fast card prices served-fast usage; the catalog row wins.
            let card = match model_meta.as_ref() {
                Some(meta) => meta.speed_tier(&speed).and_then(|t| t.pricing.clone()),
                None => crate::curated::speed_tiers(&model)
                    .and_then(|tiers| tiers.into_iter().next())
                    .and_then(|tier| tier.pricing),
            };
            Some(FastRequest::new(card))
        }
        SpeedDecision::Unsupported { warning } => {
            warnings.push(warning);
            None
        }
    };

    let tools = input.tools.unwrap_or_default();
    let (compatible_effort, effort_was_disabled) =
        compatible_reasoning_effort(cfg.api_mode, &model, !tools.is_empty(), reasoning_effort);
    reasoning_effort = compatible_effort;
    if effort_was_disabled {
        warnings.push(format!(
            "reasoning effort disabled: {model} does not support function tools with reasoning_effort on Chat Completions"
        ));
    }

    let body = build_body(
        &BodyArgs {
            model: cfg.model.clone(),
            max_tokens: cfg.max_tokens,
            system_prompt: input.system_prompt.unwrap_or_default(),
            messages: input.messages,
            tools,
            reasoning_effort,
            response_format: input.response_format,
            prompt_cache_key: resolve_prompt_cache_key(
                input.provider_options.as_ref(),
                input.cache_intent.as_ref(),
                input.session_id.as_deref(),
            ),
            system_sections: input.system_sections,
            explicit_cache_breakpoints: cfg.api_mode == ApiMode::Responses
                && supports_explicit_cache_breakpoints(&cfg.model, &cfg.api_url),
            cache_retention: cache_retention()
                .filter(|_| supports_extended_cache_retention(&cfg.model, &cfg.api_url)),
            service_tier: fast.as_ref().map(|_| PRIORITY_TIER),
        },
        cfg.api_mode,
    );
    let headers = build_headers(&cfg);
    let standard_fallback = fast
        .as_ref()
        .and_then(|_| StandardFallback::without(&body, "service_tier", FAST));

    // Aborted while we were setting up — never start the upstream request.
    if abort_reg.is_some_and(|g| g.is_fired()) {
        return;
    }
    let rx = spawn_upstream(
        if holds_audio {
            http.no_redirect
        } else {
            http.usual
        },
        UpstreamArgs {
            api_url: cfg.api_url.clone(),
            model,
            body,
            headers,
            warnings,
            fast,
            standard_fallback,
            holds_audio,
        },
    );
    let kind = match abort_reg {
        Some(g) => pump_abortable(rx, sink, PING_INTERVAL, g.watch()).await,
        None => pump(rx, sink, PING_INTERVAL).await,
    };
    // An upstream auth terminal means the cached credential was rotated
    // out from under us: drop the cache so the next attempt re-resolves.
    if kind == Some(ErrorKind::AuthExpired) {
        cache.invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_key_prefers_override_then_shared_surface_then_session() {
        let intent = PromptCacheIntent {
            surface_digest: "sha256:abc".into(),
        };
        assert_eq!(
            resolve_prompt_cache_key(
                Some(&serde_json::json!({ "prompt_cache_key": "shared-key" })),
                Some(&intent),
                Some("s_conversation"),
            )
            .as_deref(),
            Some("shared-key")
        );
        assert_eq!(
            resolve_prompt_cache_key(None, Some(&intent), Some("s_conversation")),
            derive_affinity_id("sha256:abc"),
            "a shared surface outranks the session"
        );
        assert_eq!(
            resolve_prompt_cache_key(
                Some(&serde_json::json!({ "prompt_cache_key": "  " })),
                None,
                Some("s_conversation"),
            )
            .as_deref(),
            Some("3e66265f-70e5-4dda-a97f-4fabfc61b5ed")
        );
    }

    #[test]
    fn luna_tools_disable_effort_only_on_chat_completions() {
        assert_eq!(
            compatible_reasoning_effort(
                ApiMode::ChatCompletions,
                "gpt-5.6-luna",
                true,
                Some("high")
            ),
            (Some("none"), true)
        );
        assert_eq!(
            compatible_reasoning_effort(ApiMode::Responses, "gpt-5.6-luna", true, Some("high")),
            (Some("high"), false)
        );
        assert_eq!(
            compatible_reasoning_effort(
                ApiMode::ChatCompletions,
                "gpt-5.6-luna",
                false,
                Some("high")
            ),
            (Some("high"), false)
        );
    }
}
