//! The `provider::openai::stream` iii function (spec § Provider stream
//! contract): write AssistantMessageEvent frames as JSON text messages into
//! the router-owned channel, terminal done/error last, then close.
use crate::config::{ApiMode, config_from_resolve};
use crate::errors::classify_bus_error;
use crate::reasoning::{can_be_off, own_level, reasoning_effort_for, requested};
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
use llm_router::provider_scaffold::http::require_local;
use llm_router::provider_scaffold::pump::{PING_INTERVAL, pump, pump_abortable, send_event};
use llm_router::types::events::ErrorKind;
use llm_router::types::model::Model;
use llm_router::types::router::{PromptCacheIntent, ProviderStreamInput, ProviderStreamOutput};

/// From GPT-5.4 on, OpenAI's Chat Completions calls functions only with `none`
/// (api/docs/guides/migrate-to-responses).
fn from_gpt_5_4(model: &str) -> bool {
    let version = model
        .strip_prefix("gpt-")
        .and_then(|id| id.split('-').next());
    let mut parts = version.into_iter().flat_map(|v| v.split('.'));
    let mut part = || parts.next().and_then(|part| part.parse::<u32>().ok());
    part().is_some_and(|major| (major, part().unwrap_or(0)) >= (5, 4))
}

/// On Chat Completions, models from GPT-5.4 on call functions only with `none`,
/// so it is sent also when no effort was named: the default of most is not
/// `none`. A named effort gives way to it at OpenAI's endpoint, and for GPT-6
/// Sol and the Luna models, whose own pages say so, at every one; another
/// gateway may do both, so there it is sent as named. The flag says that `none`
/// was put in here.
fn compatible_reasoning_effort(
    api_mode: ApiMode,
    official: bool,
    model: &str,
    takes_none: bool,
    has_tools: bool,
    effort: Option<String>,
) -> (Option<String>, bool) {
    // A gateway's own id (`openai/gpt-5.5`) is not matched but for Luna's: what
    // the gateway does with tools is not known, and nobody asked for `none`.
    let model = model.to_ascii_lowercase();
    let everywhere =
        (model.contains("luna") || model.starts_with("gpt-6-sol")) && !model.contains("-pro");
    let ruled_out = everywhere || takes_none && from_gpt_5_4(&model);
    let needs_none = api_mode == ApiMode::ChatCompletions
        && has_tools
        && ruled_out
        && (effort.is_none() || official || everywhere)
        && effort.as_deref() != Some("none");
    if needs_none {
        (Some("none".to_string()), true)
    } else {
        (effort, false)
    }
}

/// What the caller hears when tools turned the reasoning off: the level that was
/// lost, named or the model's own. Nothing where the model is not known to
/// reason by itself.
fn reasoning_lost(model: &str, named: Option<String>, row: &Model) -> Option<String> {
    let lost = named.or_else(|| own_level(row))?;
    Some(format!(
        "reasoning effort {lost} disabled: on Chat Completions {model} calls function tools only without reasoning; the Responses API does both"
    ))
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

pub fn make_stream(
    iii: IIIClient,
    http: reqwest::Client,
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
    http: reqwest::Client,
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
    if let Err(refused) = require_local(input.local_only, &cfg.api_url) {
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
    // Without a catalog row, the id says what it did before.
    let row = model_meta
        .clone()
        .unwrap_or_else(|| crate::curated::enrich(&model));
    let choice = match requested(input.thinking_level, input.provider_options.as_ref())
        .and_then(|asked| reasoning_effort_for(asked, &row))
    {
        Ok(choice) => choice,
        Err(refused) => {
            let _ = send_event(
                sink,
                &synthetic_error_event(&refused, &model, ErrorKind::Permanent),
            );
            return;
        }
    };
    warnings.extend(choice.warning);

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
    let named = choice.effort.clone();
    let (reasoning_effort, turned_off) = compatible_reasoning_effort(
        cfg.api_mode,
        official,
        &model,
        can_be_off(&row),
        !tools.is_empty(),
        choice.effort,
    );
    if turned_off {
        warnings.extend(reasoning_lost(&model, named, &row));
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
    fn tools_on_chat_completions_get_none_where_the_model_needs_it() {
        // Whether a named effort gives way at OpenAI's endpoint, and elsewhere.
        for (model, unnamed, at_openai, at_a_gateway) in [
            ("gpt-6-sol", Some("none"), true, true),
            ("gpt-6-luna", Some("none"), true, true),
            ("gpt-5.6-luna", Some("none"), true, true),
            ("gpt-5.4", Some("none"), true, false),
            ("gpt-5.5-2026-04-23", Some("none"), true, false),
            ("gpt-5.6-terra", Some("none"), true, false),
            ("gpt-6.1-terra", Some("none"), true, false),
            // These take no `none`.
            ("gpt-6-sol-pro", None, false, false),
            ("gpt-5.5-pro", None, false, false),
            ("gpt-6.2-sol", None, false, false),
            ("gpt-6.3-astra", None, false, false),
            // A gateway's own ids are sent what somebody asked for, but Luna's.
            ("openai/gpt-6-luna", Some("none"), true, true),
            ("openai/gpt-5.5", None, false, false),
            ("openai/gpt-6-sol", None, false, false),
            // Before GPT-5.4 both work together.
            ("gpt-5.2", None, false, false),
            ("gpt-5", None, false, false),
            ("o3", None, false, false),
            ("gpt-oss-120b", None, false, false),
        ] {
            let row = crate::curated::enrich(model);
            for (official, gives_way) in [(true, at_openai), (false, at_a_gateway)] {
                let built = |api_mode, effort: Option<&str>| {
                    let effort = effort.map(String::from);
                    let takes_none = can_be_off(&row);
                    compatible_reasoning_effort(api_mode, official, model, takes_none, true, effort)
                };
                let chat = ApiMode::ChatCompletions;
                let unnamed = (unnamed.map(String::from), unnamed.is_some());
                assert_eq!(built(chat, None), unnamed, "{model}");
                assert_eq!(built(ApiMode::Responses, None), (None, false), "{model}");
                let named = if gives_way { "none" } else { "high" };
                let expected = (Some(named.to_string()), gives_way);
                assert_eq!(built(chat, Some("high")), expected, "{model} {official}");
            }
        }
    }

    #[test]
    fn a_lost_level_is_said_also_when_it_was_the_models_own() {
        let lost = |model: &str, named: Option<&str>| {
            reasoning_lost(
                model,
                named.map(String::from),
                &crate::curated::enrich(model),
            )
        };
        assert!(lost("gpt-5.5", None).unwrap().contains("effort medium"));
        assert!(
            lost("gpt-5.5", Some("high"))
                .unwrap()
                .contains("effort high")
        );
        // Does not reason unless told to, so nothing is lost.
        assert_eq!(lost("gpt-5.4", None), None);
        assert!(lost("gpt-5.4", Some("low")).unwrap().contains("effort low"));
    }

    #[test]
    fn luna_tools_disable_effort_only_on_chat_completions() {
        for effort in ["high", "max"] {
            let guarded = |api_mode, has_tools| {
                compatible_reasoning_effort(
                    api_mode,
                    false,
                    "gpt-5.6-luna",
                    true,
                    has_tools,
                    Some(effort.to_string()),
                )
            };
            assert_eq!(
                guarded(ApiMode::ChatCompletions, true),
                (Some("none".to_string()), true)
            );
            for (api_mode, has_tools) in [
                (ApiMode::Responses, true),
                (ApiMode::ChatCompletions, false),
            ] {
                assert_eq!(
                    guarded(api_mode, has_tools),
                    (Some(effort.to_string()), false),
                    "{effort}"
                );
            }
        }
    }
}
