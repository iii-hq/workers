//! The `provider::claude-code::stream` iii function: get the OAuth token of
//! the turn's account (`provider_options.account`) from the account source
//! (the tmux worker), or, without one, from the vault (or the
//! ~/.claude/.credentials.json dev fallback); build an Anthropic Messages
//! request; and relay AssistantMessageEvent frames into the router-owned
//! channel. Sign-in and renewal live with the account source (or the
//! oauth-claude-code worker / auth-credentials vault): this provider only
//! asks for tokens.
use std::sync::Arc;

use crate::accounts::{self, AccountSource, Credential};
use crate::config::build_config;
use crate::errors::{SIGN_IN_EXPIRED, classify_bus_error};
use crate::request::{BodyArgs, add_fast_mode_beta, build_body, build_headers};
use crate::sse::synthetic_error_event;
use crate::thinking::build_thinking_config;
use crate::upstream::{Reauth, UpstreamArgs, spawn_upstream};
use crate::wire::cache::{cache_enabled, cache_ttl, messages_cache_ttl};
use crate::{auth, curated, router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::channels::open_sink;
use llm_router::chat::relay::FrameSink;
use llm_router::chat::speed::{FAST, SpeedDecision, StandardFallback, decide_speed};
use llm_router::provider_scaffold::aborts::{AbortGuard, StreamAborts};
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::provider_scaffold::http::refuse_local_only;
use llm_router::provider_scaffold::pump::{PING_INTERVAL, pump, pump_abortable, send_event};
use llm_router::types::events::ErrorKind;
use llm_router::types::router::{
    CredentialSource, ProviderResolveResponse, ProviderStreamInput, ProviderStreamOutput,
};

pub fn make_stream(
    iii: IIIClient,
    http: reqwest::Client,
    cache: ScaffoldCache,
    aborts: StreamAborts,
    accounts: Arc<dyn AccountSource>,
) -> impl Fn(ProviderStreamInput) -> BoxFuture<'static, Result<ProviderStreamOutput, Error>>
+ Send
+ Sync
+ 'static {
    move |input: ProviderStreamInput| {
        let (iii, http, cache, aborts, accounts) = (
            iii.clone(),
            http.clone(),
            cache.clone(),
            aborts.clone(),
            accounts.clone(),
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
            let sink = open_sink(&iii, &input.writer_ref).await?;
            run_stream_call(
                &iii,
                http,
                &cache,
                &accounts,
                abort_reg.as_ref(),
                input,
                sink.as_ref(),
            )
            .await;
            sink.close();
            Ok(ProviderStreamOutput { ok: true })
        })
    }
}

/// Resolve defaults for an unreachable router (api_url/max_tokens fall back
/// to the built-in defaults); shared with `count_tokens`.
pub(crate) fn default_resolve() -> ProviderResolveResponse {
    ProviderResolveResponse {
        configured: false,
        source: CredentialSource::None,
        credential: None,
        api_url: None,
        max_tokens: None,
    }
}

/// After a 401, the account's token is dropped and asked for once more.
fn reauth_for(accounts: &Arc<dyn AccountSource>, refused: accounts::AccountToken) -> Reauth {
    let accounts = accounts.clone();
    let rejected = accounts::rejected_message(&refused.account);
    Reauth {
        ask_again: Box::pin(async move {
            accounts::ask_again(accounts.as_ref(), &refused)
                .await
                .map(|fresh| fresh.map(|token| token.access_token))
        }),
        rejected,
    }
}

async fn run_stream_call(
    iii: &IIIClient,
    http: reqwest::Client,
    cache: &ScaffoldCache,
    accounts: &Arc<dyn AccountSource>,
    abort_reg: Option<&AbortGuard>,
    input: ProviderStreamInput,
    sink: &dyn FrameSink,
) {
    let model = input.model.clone(); // router id (e.g. claude-code/claude-sonnet-4-6)
    if let Err(refused) = refuse_local_only(input.local_only) {
        let _ = send_event(
            sink,
            &synthetic_error_event(&refused, &model, ErrorKind::Permanent),
        );
        return;
    }

    let mut warnings = Vec::new();
    if input.response_format.is_some() {
        // Report-and-continue (spec § stream contract): no native structured
        // output on the Messages API; the router only gates *known* models.
        warnings.push(
            "response_format ignored: claude-code has no native structured-output mode".to_string(),
        );
    }

    // Token + resolve are cached (ScaffoldCache): zero engine round trips on
    // the hot path within the TTL. The vault credential lookup below is NOT
    // cached — the vault refreshes expiring OAuth tokens on its own resolve,
    // so a cached access token could be served after expiry (an account
    // source's token is cached per account until a minute before it
    // expires, `accounts::TmuxAccounts`). Resolve only
    // carries api_url/max_tokens here; a missing router degrades to defaults
    // so the ~/.claude dev fallback still works without a full router.
    let token = cache.load_token(iii, state::STATE_SCOPE).await;
    let resolved = match cache
        .resolve(iii, crate::PROVIDER_ID, token.as_deref(), None)
        .await
    {
        Ok(r) => r,
        Err(e) => {
            if classify_bus_error(&e) == ErrorKind::AuthExpired {
                cache.invalidate();
            }
            default_resolve()
        }
    };

    // The account source (tmux) when it holds the accounts: the turn's
    // account, never the vault. Without it, today's vault / ~/.claude path,
    // but only for a turn on the global account: a pinned turn fails as
    // transient rather than run on another account's token.
    let requested = accounts::requested_account(input.provider_options.as_ref());
    let (credential, account_token) =
        match accounts::credential(accounts.as_ref(), requested, || {
            auth::fetch_fresh_credential(iii)
        })
        .await
        {
            Ok(Credential::Account(token)) => (Some(token.credential()), Some(token)),
            Ok(Credential::Legacy(credential)) => {
                if credential.as_ref().is_some_and(auth::expired) {
                    let _ = send_event(
                        sink,
                        &synthetic_error_event(SIGN_IN_EXPIRED, &model, ErrorKind::AuthExpired),
                    );
                    return;
                }
                (credential, None)
            }
            Err(e) => {
                let _ = send_event(sink, &synthetic_error_event(&e.message(), &model, e.kind()));
                return;
            }
        };
    let cfg = match build_config(
        &model,
        input.max_output_tokens,
        &resolved,
        credential.as_ref(),
    ) {
        Ok(c) => c,
        Err(e) => {
            let _ = send_event(
                sink,
                &synthetic_error_event(&e.to_string(), &model, ErrorKind::Permanent),
            );
            return;
        }
    };

    // model_meta is a hint, never source of truth (spec): absent → the
    // catalog is authoritative. Adaptive thinking needs no budget data, so
    // a missing record costs nothing on the request path.
    let model_meta = match input.model_meta {
        Some(m) => Some(m),
        None => router_client::models_get(iii, &model).await,
    };
    let thinking_build = build_thinking_config(input.thinking_level, model_meta.as_ref());
    warnings.extend(thinking_build.warnings);
    // Fast mode: only where the catalog row (or, without one, the curated
    // list) offers it; anything else runs at standard speed with a warning.
    let speed = match decide_speed(
        input.provider_options.as_ref(),
        &cfg.model,
        model_meta.as_ref(),
        |speed| speed == FAST && curated::supports_fast(&cfg.model),
    ) {
        SpeedDecision::Standard => None,
        SpeedDecision::Route(speed) => Some(speed),
        SpeedDecision::Unsupported { warning } => {
            warnings.push(warning);
            None
        }
    };

    // Defense in depth: never POST an empty messages array — Anthropic rejects
    // it with a 400 ("messages: at least one message is required"). Surface a
    // clear provider error frame instead of a cryptic upstream failure. The
    // harness/context-manager guards make this unreachable in practice.
    if input.messages.is_empty() {
        let _ = send_event(
            sink,
            &synthetic_error_event(
                "refusing to call claude-code with an empty messages array \
                 (messages: at least one message is required)",
                &model,
                ErrorKind::Permanent,
            ),
        );
        return;
    }

    let body = build_body(
        &BodyArgs {
            model: cfg.model.clone(),
            max_tokens: cfg.max_tokens,
            system_prompt: input.system_prompt.unwrap_or_default(),
            system_sections: input.system_sections,
            messages: input.messages,
            tools: input.tools.unwrap_or_default(),
            thinking: thinking_build.config,
            effort: thinking_build.effort,
            speed: speed.clone(),
            cache_enabled: cache_enabled(),
            cache_ttl: cache_ttl(),
            messages_cache_ttl: messages_cache_ttl(),
        },
        &mut warnings,
    );
    let mut headers = build_headers(&cfg);
    add_fast_mode_beta(&mut headers, &body);
    let standard_fallback = speed
        .as_deref()
        .and_then(|speed| StandardFallback::without(&body, "speed", speed));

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
            standard_fallback,
            reauth: account_token
                .clone()
                .map(|token| reauth_for(accounts, token)),
        },
    );
    let kind = match abort_reg {
        Some(g) => pump_abortable(rx, sink, PING_INTERVAL, g.watch()).await,
        None => pump(rx, sink, PING_INTERVAL).await,
    };
    // An upstream auth terminal means the cached credential was rotated out
    // from under us: drop the cache so the next attempt re-resolves, and the
    // account's token so the next turn asks for it again.
    if kind == Some(ErrorKind::AuthExpired) {
        cache.invalidate();
        if let Some(token) = &account_token {
            accounts.invalidate(&token.account);
        }
    }
}
