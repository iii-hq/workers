//! The `provider::deepseek::stream` iii function (spec § Provider stream
//! contract): write AssistantMessageEvent frames as JSON text messages into
//! the router-owned channel, terminal done/error last, then close.
use crate::config::{config_from_resolve, upstream_timeout};
use crate::errors::classify_bus_error;
use crate::reasoning::{ReasoningParams, is_reasoning_model, native_thinking, resolve};
use crate::request::{BodyArgs, build_body, build_headers};
use crate::sse::synthetic_error_event;
use crate::upstream::{UpstreamArgs, spawn_upstream};
use crate::wire::messages::{carries_images, prefix_change_note};
use crate::{router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::channels::open_sink;
use llm_router::chat::relay::FrameSink;
use llm_router::provider_scaffold::aborts::{AbortGuard, StreamAborts};
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::provider_scaffold::effort;
use llm_router::provider_scaffold::http::require_local;
use llm_router::provider_scaffold::pump::{PING_INTERVAL, pump, pump_abortable, send_event};
use llm_router::types::events::ErrorKind;
use llm_router::types::model::ThinkingLevel;
use llm_router::types::router::{ProviderStreamInput, ProviderStreamOutput};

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

    // model_meta is a hint, never source of truth (spec): absent → the
    // catalog is authoritative → id-pattern fallback as a last resort.
    let model_meta = match input.model_meta {
        Some(m) => Some(m),
        None => router_client::models_get(iii, &model).await,
    };
    // Report-and-continue: DeepSeek has no strict json_schema mode, so a
    // schema rides as unvalidated json_object output.
    if input
        .response_format
        .as_ref()
        .is_some_and(|rf| rf.schema.is_some())
    {
        warnings.push(
            "response_format schema unsupported: DeepSeek runs json_object mode without schema validation"
                .to_string(),
        );
    }
    // Report-and-continue: the wire layer degrades images to a text marker
    // rather than 400-ing the turn on an API that takes text only.
    if carries_images(&input.messages) {
        warnings.push(format!("images dropped: {model} takes text input only"));
    }
    // DeepSeek's cache reuses the longest unchanged request prefix: name the
    // already-sent row this request rewrote, so the cache loss has a cause.
    if let Some(session_id) = input.session_id.as_deref() {
        let system_prompt = input.system_prompt.as_deref().unwrap_or_default();
        if let Some(note) = prefix_change_note(session_id, &input.messages, system_prompt) {
            tracing::warn!(session_id, %note, "wire request rewrote an already-sent row");
            warnings.push(note);
        }
    }

    let reasoning = is_reasoning_model(
        &model,
        model_meta.as_ref().and_then(|m| m.supports_thinking),
    );
    if input.thinking_level.is_some() && !reasoning {
        // Report-and-continue: the request still succeeds without thinking.
        warnings.push(format!(
            "thinking_level ignored: {model} is not a reasoning model"
        ));
    }
    // The native on/off switch is exact or nothing: a misspelt off switch
    // must not silently run at full effort.
    let native = match native_thinking(input.provider_options.as_ref()) {
        Ok(native) => native,
        Err(message) => {
            let _ = send_event(
                sink,
                &synthetic_error_event(&message, &model, ErrorKind::Permanent),
            );
            return;
        }
    };
    let level = input.thinking_level;
    if native == Some("disabled") && level.is_some_and(|level| level != ThinkingLevel::Off) {
        // Report-and-continue: off was asked for explicitly, so off wins.
        warnings.push("thinking_level ignored: provider_options turn thinking off".to_string());
    }
    let options = input.provider_options.as_ref();
    let ReasoningParams {
        thinking,
        reasoning_effort,
    } = resolve(input.thinking_level, reasoning, native);
    let exact = match effort::exact(input.thinking_level, options, model_meta.as_ref()) {
        Ok(exact) => exact.filter(|_| reasoning && thinking != Some("disabled")),
        Err(message) => {
            let _ = send_event(
                sink,
                &synthetic_error_event(&message, &model, ErrorKind::Permanent),
            );
            return;
        }
    };
    // The model's own word beats what the shared one comes nearest to.
    let thinking = thinking.or(exact.as_ref().map(|_| "enabled"));
    let row = model_meta.as_ref();
    let reasoning_effort = exact.or_else(|| {
        // The table's word where the row has it, else the row's nearest.
        let word = reasoning_effort?;
        match effort::takes(word, row) {
            true => Some(word.to_string()),
            false => effort::nearest(input.thinking_level?, row),
        }
    });

    let body = build_body(&BodyArgs {
        model: cfg.model.clone(),
        max_tokens: cfg.max_tokens,
        system_prompt: input.system_prompt.unwrap_or_default(),
        messages: input.messages,
        tools: input.tools.unwrap_or_default(),
        thinking,
        reasoning_effort,
        response_format: input.response_format,
    });
    let headers = build_headers(&cfg);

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
            first_token_timeout: upstream_timeout(),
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
