//! Boot wiring: function surface, the router::on-ready observer, and the
//! declare-with-backoff loop (spec § Registration lifecycle).
use crate::config::DEFAULT_MAX_TOKENS;
use crate::discovery::{make_refresh_models, refresh_models};
use crate::errors::invalid_request_from_serde;
use crate::exchange::BearerCache;
use crate::login::{make_login_poll, make_login_start};
use crate::stream_fn::make_stream;
use crate::surface;
use crate::{PROVIDER_ID, router_client, state};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use llm_router::provider_scaffold::aborts::{StreamAborts, make_abort};
use llm_router::provider_scaffold::registration::typed_async_with_bad_request;
use llm_router::provider_scaffold::router_client::observe_router_ready;
use llm_router::types::router::{
    ProviderDeclaration, ProviderDefaults, ProviderLocality, ProviderReadyAck, RouterReadyEvent,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

/// Env var carrying a GitHub OAuth token as a login-less fallback (the
/// worker's own auth chain reads it; the router never holds a credential
/// for this provider, so the declaration names no env var).
pub const CREDENTIAL_ENV_VAR: &str = "GITHUB_COPILOT_OAUTH_TOKEN";

pub fn declaration() -> ProviderDeclaration {
    ProviderDeclaration {
        id: PROVIDER_ID.into(),
        display_name: Some("GitHub Copilot".into()),
        // Copilot owns its authentication (device flow), like Codex.
        credential_env_var: None,
        defaults: Some(ProviderDefaults {
            // Deliberately no api_url default: the router's resolve step
            // falls back to this value when the operator has not set one, and
            // a default here would outrank the endpoint the token exchange
            // names — pinning individual and Enterprise tenants to the
            // generic host. Absent, the exchange endpoint wins and
            // `exchange::DEFAULT_API_URL` remains the last resort.
            api_url: None,
            max_tokens: Some(DEFAULT_MAX_TOKENS),
            extra: BTreeMap::new(),
        }),
        // The router's default {api_key, api_url, max_tokens} slice. The
        // api_key field goes unused — signing in is the device flow and the
        // credential lives in iii-state — but the console renders a fixed
        // field set per provider regardless of what a custom schema
        // declares, so a custom one would buy nothing and cost `max_tokens`
        // (the router rejects custom-schema fields containing "token"
        // unless marked write-only).
        config_schema: None,
        supports_model_listing: Some(true),
        supports_voice_listing: None,
        // Starting point for callers that name no model. The router ranks
        // by variant in this order (GPT Terra, Sol, Astra, Luna, then Claude
        // Sonnet, Opus, Fable, Haiku), then the newest version within the
        // variant.
        default_models: Some(vec![
            "copilot/gpt-6.1-terra".into(),
            "copilot/gpt-6-terra".into(),
            "copilot/gpt-5.6-terra".into(),
            "copilot/gpt-6.1-sol".into(),
            "copilot/gpt-6-sol".into(),
            "copilot/gpt-5.6-sol".into(),
            "copilot/gpt-6.1-astra".into(),
            "copilot/gpt-6-astra".into(),
            "copilot/gpt-5.6-astra".into(),
            "copilot/gpt-6.1-luna".into(),
            "copilot/gpt-6-luna".into(),
            "copilot/gpt-5.6-luna".into(),
            "copilot/claude-sonnet-5.5".into(),
            "copilot/claude-sonnet-5".into(),
            "copilot/claude-opus-5.5".into(),
            "copilot/claude-opus-5".into(),
            "copilot/claude-fable-5.1".into(),
            "copilot/claude-haiku-5.5".into(),
            "copilot/claude-haiku-4.5".into(),
        ]),
        // None: a chat that names no level runs at the model's own default.
        default_thinking_level: None,
        context_overflow_hint: None,
        credential_optional: None,
        // Signed in to an account service, whatever `api_url` says.
        locality: Some(ProviderLocality::Remote),
        // No static slice: GET /models is the source of truth once a login
        // exists, and a refresh fires right after registration.
        models: None,
        // Self-reported; availability mapping only, never authorization.
        worker_id: Some("provider-github-copilot".into()),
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
                    "[provider-github-copilot] store registration_token failed ({e}); retrying in {delay:?}"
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
/// A token mismatch also lands here — it never resolves on its own and
/// needs the operator to clear the binding (logged every attempt).
pub async fn declare_with_backoff(iii: IIIClient) {
    let mut delay = Duration::from_millis(500);
    loop {
        match declare_once(&iii).await {
            Ok(()) => {
                println!("[provider-github-copilot] registered with llm-router");
                return;
            }
            Err(e) => {
                eprintln!("[provider-github-copilot] register failed ({e}); retrying in {delay:?}");
            }
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(10));
    }
}

/// Register, then populate the catalog from the live API. The declaration
/// carries no models, so the slice is empty until this refresh lands (and
/// stays empty until a login exists); failures are logged and left to the
/// next refresh.
pub async fn declare_and_refresh(iii: IIIClient, http: reqwest::Client, cache: BearerCache) {
    declare_with_backoff(iii.clone()).await;
    match refresh_models(&iii, &http, &cache, false).await {
        Ok(0) => println!(
            "[provider-github-copilot] catalog empty — sign in via provider::github-copilot::login::start"
        ),
        Ok(count) => println!("[provider-github-copilot] catalog refreshed: {count} models"),
        Err(e) => eprintln!("[provider-github-copilot] post-register refresh failed ({e})"),
    }
}

pub async fn register_provider(iii: IIIClient) -> Result<(), Error> {
    // Streaming uses no total timeout (the router owns stream budgets);
    // connect failures surface fast.
    let http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .build()
        .expect("reqwest client");

    // request_id → live upstream cancel, shared by stream (registers) and
    // abort (signals) — see llm_router::provider_scaffold::aborts.
    let aborts = StreamAborts::new();
    // Copilot bearer cache shared by streaming and discovery.
    let cache = BearerCache::new();

    iii.register_function(
        surface::STREAM_ID,
        llm_router::provider_scaffold::registration::typed_async_with_inputs(
            make_stream(iii.clone(), http.clone(), aborts.clone(), cache.clone()),
            invalid_request_from_serde,
            invalid_request_from_serde,
            &[],
        )
        .description(surface::STREAM_DESC),
    );
    iii.register_function(
        surface::ABORT_ID,
        typed_async_with_bad_request(make_abort(aborts), invalid_request_from_serde)
            .description(surface::ABORT_DESC)
            // Control-plane callback (router::abort fan-out) — hide from the
            // agent-facing catalog like the other providers' abort functions.
            .metadata(serde_json::json!({ "internal": true })),
    );
    iii.register_function(
        surface::REFRESH_MODELS_ID,
        RegisterFunction::new_async(make_refresh_models(
            iii.clone(),
            http.clone(),
            cache.clone(),
        ))
        .description(surface::REFRESH_MODELS_DESC),
    );
    // Both carry the device code, which exchanges for the GitHub OAuth token:
    // registered with `observable: false` so no observer receives it.
    iii.register_function(
        surface::LOGIN_START_ID,
        RegisterFunction::new_async(make_login_start(http.clone()))
            .description(surface::LOGIN_START_DESC)
            .observable(false),
    );
    // login::poll refreshes the catalog on success so the picker fills the
    // moment the operator finishes signing in.
    {
        let poll = make_login_poll(iii.clone(), http.clone());
        let (iii_poll, http_poll, cache_poll) = (iii.clone(), http.clone(), cache.clone());
        iii.register_function(
            surface::LOGIN_POLL_ID,
            RegisterFunction::new_async(move |req: crate::login::LoginPollRequest| {
                let out = poll(req);
                let (iii, http, cache) = (iii_poll.clone(), http_poll.clone(), cache_poll.clone());
                async move {
                    let resp = out.await?;
                    if resp.status == crate::login::LoginStatus::Ok {
                        tokio::spawn(async move {
                            match refresh_models(&iii, &http, &cache, false).await {
                                Ok(count) => println!(
                                    "[provider-github-copilot] signed in; catalog refreshed: {count} models"
                                ),
                                Err(e) => eprintln!(
                                    "[provider-github-copilot] post-login refresh failed ({e})"
                                ),
                            }
                        });
                    }
                    Ok::<_, Error>(resp)
                }
            })
            .description(surface::LOGIN_POLL_DESC)
            .observable(false),
        );
    }

    {
        let (iii_status, http_status) = (iii.clone(), http.clone());
        iii.register_function(
            surface::AUTH_STATUS_ID,
            RegisterFunction::new_async(move |_: crate::profile::AuthStatusRequest| {
                let (iii, http) = (iii_status.clone(), http_status.clone());
                async move { Ok::<_, Error>(crate::profile::read_status(&iii, &http).await) }
            })
            .description(surface::AUTH_STATUS_DESC)
            .metadata(json!({ "internal": true })),
        );
    }

    // Re-declare whenever the router starts: this handler is the target of
    // the worker's observer of router::on-ready (observed below).
    {
        let iii_ready = iii.clone();
        let http_ready = http.clone();
        let cache_ready = cache.clone();
        iii.register_function(
            surface::ON_ROUTER_READY_ID,
            RegisterFunction::new_async(move |_event: RouterReadyEvent| {
                let (iii, http, cache) =
                    (iii_ready.clone(), http_ready.clone(), cache_ready.clone());
                async move {
                    tokio::spawn(declare_and_refresh(iii, http, cache));
                    Ok::<_, Error>(ProviderReadyAck { ok: true })
                }
            })
            .description(surface::ON_ROUTER_READY_DESC)
            // Invoked by id (the router's ready fan-out), never discovered —
            // tagged internal like every other provider's ready handler.
            .metadata(json!({ "internal": true })),
        );
    }
    // The observer outlives router restarts: it waits `pending` while
    // llm-router is down, and every router start's ready event reaches it.
    observe_router_ready(&iii, surface::ON_ROUTER_READY_ID);

    // Boot declare, off the boot path (a missing router must not block boot).
    tokio::spawn(declare_and_refresh(iii, http, cache));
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

    #[test]
    fn declaration_declares_no_api_url_default() {
        // A default here would outrank the endpoint the token exchange names
        // (llm-router resolve falls back to it), pinning individual and
        // Enterprise tenants to the generic host.
        let d = declaration();
        assert_eq!(d.defaults.as_ref().unwrap().api_url, None);
        assert_eq!(
            d.defaults.as_ref().unwrap().max_tokens,
            Some(super::DEFAULT_MAX_TOKENS)
        );
    }

    #[test]
    fn declaration_owns_its_authentication() {
        // The device-flow token lives in this worker's state and the worker
        // reads GITHUB_COPILOT_OAUTH_TOKEN itself; declaring the env var would
        // make consoles treat Copilot as an API-key provider with no key.
        assert_eq!(super::CREDENTIAL_ENV_VAR, "GITHUB_COPILOT_OAUTH_TOKEN");
        assert_eq!(declaration().credential_env_var, None);
    }
}
