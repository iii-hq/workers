//! Boot wiring: function surface, the router::on-ready observer, and the
//! declare-with-backoff loop (spec § Registration lifecycle).
use crate::accounts::{Codex, CodexAuth};
use crate::config::{DEFAULT_API_URL, DEFAULT_MAX_TOKENS};
use crate::discovery::{
    CatalogRefreshState, make_refresh_models, refresh_models, refresh_models_periodically,
};
use crate::errors::invalid_request_from_serde;
use crate::session::AuthManager;
use crate::stream_fn::make_stream;
use crate::surface;
use crate::{PROVIDER_ID, router_client, state};
use iii_harness_accounts::Accounts;
use iii_harness_accounts::wire::{ChangeKind, OwnerEvent, SignInState};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use llm_router::provider_scaffold::aborts::{StreamAborts, make_abort};
use llm_router::provider_scaffold::cache::ScaffoldCache;
use llm_router::provider_scaffold::registration::typed_async_with_bad_request;
use llm_router::provider_scaffold::router_client::observe_router_ready;
use llm_router::types::router::{
    ProviderDeclaration, ProviderDefaults, ProviderLocality, ProviderReadyAck, RouterReadyEvent,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

pub fn declaration() -> ProviderDeclaration {
    ProviderDeclaration {
        id: PROVIDER_ID.into(),
        display_name: Some("Codex".into()),
        // OAuth-only: credentials come from the provider session, never
        // from a router-config api_key or an env var.
        credential_env_var: None,
        defaults: Some(ProviderDefaults {
            api_url: Some(DEFAULT_API_URL.into()),
            max_tokens: Some(DEFAULT_MAX_TOKENS),
            extra: BTreeMap::new(),
        }),
        config_schema: None,
        // The authenticated Codex `/models` endpoint is reconciled after
        // registration and periodically while the worker is running.
        supports_model_listing: Some(true),
        supports_voice_listing: None,
        // Starting point for callers that name no model. The router ranks
        // by variant in this order (Terra, then Sol, then Astra, then Luna), then the
        // newest version within the variant.
        default_models: Some(vec![
            "codex/gpt-6.1-terra".into(),
            "codex/gpt-6-terra".into(),
            "codex/gpt-5.6-terra".into(),
            "codex/gpt-6.1-sol".into(),
            "codex/gpt-6-sol".into(),
            "codex/gpt-5.6-sol".into(),
            "codex/gpt-6.1-astra".into(),
            "codex/gpt-6-astra".into(),
            "codex/gpt-5.6-astra".into(),
            "codex/gpt-6.1-luna".into(),
            "codex/gpt-6-luna".into(),
            "codex/gpt-5.6-luna".into(),
        ]),
        // None: a chat that names no level runs at the model's own default.
        default_thinking_level: None,
        context_overflow_hint: None,
        credential_optional: None,
        // Signed in to an account service, whatever `api_url` says.
        locality: Some(ProviderLocality::Remote),
        models: None,
        worker_id: Some("provider-openai-codex".into()),
        // The mark the console paints beside this provider's models; the
        // router carries it verbatim in `router::provider::list`.
        icon_svg: Some(
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icon.svg")).into(),
        ),
    }
}

/// One registration attempt: declare (with the persisted token when present)
/// and persist the token the router returns.
pub async fn declare_once(iii: &IIIClient) -> Result<(), Error> {
    let token = state::load_token(iii).await;
    let mut payload = serde_json::to_value(declaration()).expect("serializable declaration");
    if let Some(t) = &token {
        payload["token"] = json!(t);
    }
    let resp = router_client::register(iii, payload).await?;
    if let Some(t) = resp.get("registration_token").and_then(Value::as_str)
        && token.as_deref() != Some(t)
    {
        persist_registration_token(iii, t).await?;
    }
    Ok(())
}

async fn persist_registration_token(iii: &IIIClient, token: &str) -> Result<(), Error> {
    let mut delay = Duration::from_millis(200);
    for attempt in 0..5 {
        match state::store_token(iii, token).await {
            Ok(()) => return Ok(()),
            Err(e) if attempt < 4 => {
                eprintln!(
                    "[provider-openai-codex] store registration_token failed ({e}); retrying in {delay:?}"
                );
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(2));
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!("persist_registration_token loop always returns");
}

/// Retry until acknowledged: covers provider-before-router boot order.
pub async fn declare_with_backoff(iii: IIIClient) {
    let mut delay = Duration::from_millis(500);
    loop {
        match declare_once(&iii).await {
            Ok(()) => {
                println!("[provider-openai-codex] registered with llm-router");
                return;
            }
            Err(e) => {
                eprintln!("[provider-openai-codex] register failed ({e}); retrying in {delay:?}");
            }
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(10));
    }
}

/// Register and reconcile the authenticated backend catalog.
pub async fn declare_and_refresh(
    iii: IIIClient,
    http: reqwest::Client,
    refresh_state: Arc<CatalogRefreshState>,
    auth: CodexAuth,
) {
    declare_with_backoff(iii.clone()).await;
    match refresh_models(&iii, &http, &refresh_state, true, &auth).await {
        Ok(count) => println!("[provider-openai-codex] catalog reconciled: {count} models"),
        Err(e) => eprintln!(
            "[provider-openai-codex] post-register reconcile failed ({e}); keeping last known catalog"
        ),
    }
}

/// Until the default account may have other models: it is another one, or a
/// sign-in is done. Never without accounts.
async fn other_models(changes: &mut Option<broadcast::Receiver<OwnerEvent>>) {
    let Some(changes) = changes else {
        return std::future::pending().await;
    };
    loop {
        match changes.recv().await {
            Ok(event) if event.change == ChangeKind::Default => return,
            Ok(event) if event.state == Some(SignInState::Done) => return,
            Ok(_) => {}
            Err(broadcast::error::RecvError::Lagged(_)) => return,
            Err(broadcast::error::RecvError::Closed) => return std::future::pending().await,
        }
    }
}

/// Upstream read-silence bound, overridable via `PROVIDER_READ_TIMEOUT_SECS`:
/// a fixed 120s cap must not undercut router idle/stream budgets deliberately
/// raised for slow endpoints (long prompt eval on self-hosted gateways).
fn read_timeout() -> Duration {
    std::env::var("PROVIDER_READ_TIMEOUT_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .map(Duration::from_secs)
        .unwrap_or(Duration::from_secs(120))
}

/// The provider's own session (`session.rs`), with OpenAI as its issuer.
fn session(iii: &IIIClient) -> Arc<AuthManager> {
    // OAuth POST bodies must never be forwarded to a redirect target.
    let oauth_http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .expect("OAuth HTTP client");
    AuthManager::new(iii.clone(), oauth_http)
}

/// Register the provider without its accounts: nothing outside the engine is
/// looked at but the Codex CLI's own sign-in.
pub async fn register_provider(iii: IIIClient) -> Result<(), Error> {
    let auth = session(&iii);
    register_provider_with_auth(iii, auth).await
}

/// Register the provider and, as the owner of the `codex` accounts of this
/// computer, `provider::openai-codex::accounts::*`. Whoever stops the worker
/// awaits [`Accounts::shutdown`] first.
pub async fn register_provider_and_accounts(iii: IIIClient) -> Result<Accounts<Codex>, Error> {
    let session = session(&iii);
    let accounts = Accounts::new(Codex::new(session.clone()));
    register(iii.clone(), CodexAuth::new(session, accounts.clone())).await?;
    iii_harness_accounts::register(&iii, crate::accounts::PREFIX, &accounts);
    register_home(&iii, &accounts);
    Ok(accounts)
}

/// `provider::openai-codex::accounts::home` (harness-hub W8): where Codex
/// runs on an account, for acp-client and tmux.
fn register_home(iii: &IIIClient, accounts: &Accounts<Codex>) {
    use crate::accounts::home::{HOME_DESC, HOME_ID, HomeRequest, home};
    let accounts = accounts.clone();
    iii.register_function(
        HOME_ID,
        RegisterFunction::new_async(move |request: HomeRequest| {
            let accounts = accounts.clone();
            async move {
                home(&accounts, request)
                    .await
                    .map_err(|refusal| Error::Handler(refusal.to_string()))
            }
        })
        .description(HOME_DESC)
        .metadata(json!({ "internal": true })),
    );
}

/// Register using an injected session authority (also used by hermetic engine
/// tests). Production uses `register_provider`, with the fixed OpenAI issuer.
pub async fn register_provider_with_auth(
    iii: IIIClient,
    auth: Arc<AuthManager>,
) -> Result<(), Error> {
    register(iii, auth.into()).await
}

async fn register(iii: IIIClient, auth: CodexAuth) -> Result<(), Error> {
    // Shared per-process cache for the registration token and the resolve
    // response (see llm_router::provider_scaffold::cache). Invalidated on
    // router::on-ready — a restarted router may carry new config and reissues
    // declare/refresh anyway — and on upstream auth errors (stream_fn).
    let cache = ScaffoldCache::new();
    // Reads are silence-bounded: a stalled upstream otherwise pings the router
    // past its idle guard until the engine kills the call at stream_timeout.
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(read_timeout())
        .build()
        .expect("reqwest client");
    let refresh_state = Arc::new(CatalogRefreshState::default());

    // request_id → live upstream cancel, shared by stream (registers) and
    // abort (signals) — see llm_router::provider_scaffold::aborts.
    let aborts = StreamAborts::new();

    iii.register_function(
        surface::STREAM_ID,
        llm_router::provider_scaffold::registration::typed_async_with_inputs(
            make_stream(
                iii.clone(),
                http.clone(),
                cache.clone(),
                aborts.clone(),
                auth.clone(),
            ),
            invalid_request_from_serde,
            invalid_request_from_serde,
            &[],
        )
        .description(surface::STREAM_DESC)
        .metadata(json!({ "internal": true })),
    );
    iii.register_function(
        surface::ABORT_ID,
        typed_async_with_bad_request(make_abort(aborts), invalid_request_from_serde)
            .description(surface::ABORT_DESC)
            .metadata(json!({ "internal": true })),
    );
    iii.register_function(
        surface::REFRESH_MODELS_ID,
        RegisterFunction::new_async(make_refresh_models(
            iii.clone(),
            http.clone(),
            refresh_state.clone(),
            auth.clone(),
        ))
        .description(surface::REFRESH_MODELS_DESC)
        .metadata(json!({ "internal": true })),
    );
    iii.register_function(
        surface::COUNT_TOKENS_ID,
        llm_router::provider_scaffold::registration::typed_async_with_inputs(
            |req: crate::count_tokens::CountTokensRequest| async move {
                crate::count_tokens::handle(req)
            },
            llm_router::provider_scaffold::registration::sdk_decode_error,
            |e| crate::errors::invalid_request(format!("bad CountTokensRequest: {e}")),
            &[],
        )
        .response_format(llm_router::provider_scaffold::registration::schema_of::<
            crate::count_tokens::CountTokensResponse,
        >())
        .description(surface::COUNT_TOKENS_DESC)
        .metadata(json!({ "internal": true })),
    );
    {
        // Agent-callable on purpose: images have no router front door, and
        // this path never touches the router's token accounting or budgets.
        let iii_image = iii.clone();
        let http_image = http.clone();
        let cache_image = cache.clone();
        let auth_image = auth.clone();
        iii.register_function(
            surface::IMAGE_GENERATE_ID,
            RegisterFunction::new_async(move |req: crate::image::ImageGenerateRequest| {
                let (iii, http, cache, auth) = (
                    iii_image.clone(),
                    http_image.clone(),
                    cache_image.clone(),
                    auth_image.clone(),
                );
                async move { crate::image::handle(&iii, &http, &cache, &auth, req).await }
            })
            .description(surface::IMAGE_GENERATE_DESC),
        );
    }
    iii.register_function(
        surface::IMAGE_READ_ID,
        RegisterFunction::new_async(|req: crate::image::ImageReadRequest| async move {
            crate::image::read(req).await
        })
        .description(surface::IMAGE_READ_DESC),
    );

    {
        let iii_ready = iii.clone();
        let http_ready = http.clone();
        let refresh_state_ready = refresh_state.clone();
        let cache_ready = cache.clone();
        let auth_ready = auth.clone();
        iii.register_function(
            surface::ON_ROUTER_READY_ID,
            RegisterFunction::new_async(move |_event: RouterReadyEvent| {
                let (iii, http, refresh_state) = (
                    iii_ready.clone(),
                    http_ready.clone(),
                    refresh_state_ready.clone(),
                );
                let auth = auth_ready.clone();
                cache_ready.invalidate();
                async move {
                    tokio::spawn(declare_and_refresh(iii, http, refresh_state, auth));
                    Ok::<_, Error>(ProviderReadyAck { ok: true })
                }
            })
            .description(surface::ON_ROUTER_READY_DESC)
            .metadata(json!({ "internal": true })),
        );
    }
    // The observer outlives router restarts: it waits `pending` while
    // llm-router is down, and every router start's ready event reaches it.
    observe_router_ready(&iii, surface::ON_ROUTER_READY_ID);

    crate::login::register(&iii, auth.session().clone());
    crate::token::register(&iii, auth.clone());
    {
        let mut changed = auth.session().subscribe();
        let mut accounts = auth.accounts().map(Accounts::changes);
        let (iii, http, refresh_state, auth) = (
            iii.clone(),
            http.clone(),
            refresh_state.clone(),
            auth.clone(),
        );
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    signed_in = changed.changed() => if signed_in.is_err() { return },
                    () = other_models(&mut accounts) => {}
                }
                cache.invalidate();
                if let Err(e) = refresh_models(&iii, &http, &refresh_state, true, &auth).await {
                    tracing::warn!(error = %e, "Codex signed in; catalog refresh failed");
                }
            }
        });
    }

    tokio::spawn(declare_and_refresh(
        iii.clone(),
        http.clone(),
        refresh_state.clone(),
        auth.clone(),
    ));
    tokio::spawn(refresh_models_periodically(iii, http, refresh_state, auth));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::declaration;

    /// The harness puts a declared level on a new chat that names none, so none
    /// is declared: "Default" is the model's own.
    #[test]
    fn a_new_chat_is_given_no_level() {
        assert_eq!(declaration().default_thinking_level, None);
    }
}
