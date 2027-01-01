//! Dynamic Codex model discovery through the authenticated ChatGPT backend.
//!
//! The backend's `/models` response is the authoritative provider slice. A
//! successful non-empty refresh replaces the router slice wholesale, so newly
//! published models appear and retired models disappear. Failed or empty
//! refreshes leave the last known router catalog untouched.
use crate::accounts::{CallAuth, CodexAuth};
use crate::config::{CodexBackendConfig, build_backend_config};
use crate::request::{CODEX_COMPAT_VERSION, build_backend_headers};
use crate::{PROVIDER_ID, router_client, state as registration_state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::chat::speed::{FAST, STANDARD};
use llm_router::types::model::{Model, ReasoningEffort, SpeedTier};
use llm_router::types::router::{CredentialSource, ProviderResolveResponse, RefreshModelsResponse};
use reqwest::header::ETAG;
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

/// Match the Codex app's refresh cadence. The worker keeps a timer of its own
/// for this, so the router's rounds are answered from what it read last.
pub const MODELS_REFRESH_INTERVAL: Duration = Duration::from_secs(3 * 60);

/// The backend does not currently advertise an output-token cap. The Responses
/// endpoint owns the real limit and rejects `max_output_tokens`, so this remains
/// conservative router metadata rather than a request parameter.
const DEFAULT_MAX_OUTPUT_TOKENS: u64 = 128_000;
const DEFAULT_CONTEXT_WINDOW: u64 = 128_000;

#[derive(Debug, Default)]
pub struct CatalogRefreshState {
    snapshot: Mutex<Option<CatalogSnapshot>>,
}

impl CatalogRefreshState {
    /// The answer to a request that needs no look at Codex: how many models it
    /// had last. `None` before the first answer, or when somebody asked.
    async fn known(&self, request: &RefreshModelsRequest) -> Option<usize> {
        let last = self.snapshot.lock().await;
        last.as_ref()
            .filter(|_| request.timed)
            .map(|last| last.count)
    }
}

#[derive(Debug)]
struct CatalogSnapshot {
    etag: Option<String>,
    count: usize,
}

#[derive(Debug)]
pub(crate) struct FetchedCatalog {
    models: Vec<Model>,
    etag: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ModelsResponse {
    models: Vec<CodexModel>,
}

#[derive(Debug, Deserialize)]
struct CodexModel {
    slug: String,
    display_name: String,
    visibility: String,
    #[serde(default)]
    priority: i32,
    #[serde(default)]
    context_window: Option<u64>,
    #[serde(default)]
    max_context_window: Option<u64>,
    #[serde(default)]
    max_output_tokens: Option<u64>,
    #[serde(default)]
    supported_reasoning_levels: Vec<ReasoningLevel>,
    /// The level the model runs at when a request names none.
    #[serde(default)]
    default_reasoning_level: Option<String>,
    #[serde(default)]
    input_modalities: Vec<String>,
    /// Faster tiers the account can request per model, e.g.
    /// `{id: "priority", name: "Fast", description: "2x speed, increased usage"}`.
    #[serde(default)]
    service_tiers: Vec<ServiceTier>,
}

#[derive(Debug, Deserialize)]
struct ServiceTier {
    id: String,
    #[serde(default)]
    description: Option<String>,
}

/// The backend tier id fast mode maps to (what the Codex CLI's Fast sends).
pub const PRIORITY_TIER: &str = "priority";

/// A catalog row's tiers → the speeds to choose from, in its order:
/// `priority` is the neutral `fast`, any other keeps its own name.
fn speed_tiers(tiers: &[ServiceTier]) -> Option<Vec<SpeedTier>> {
    let mut seen = HashSet::new();
    let speeds: Vec<SpeedTier> = tiers
        .iter()
        .map(|tier| (speed_of(tier.id.trim()), tier))
        .filter(|(speed, _)| !["", STANDARD, "default", "auto"].contains(speed))
        .filter(|(speed, _)| seen.insert(speed.to_string()))
        .map(|(speed, tier)| SpeedTier {
            speed: speed.to_string(),
            description: tier.description.clone(),
            // Subscription backend: usage draws on the plan, not a per-token card.
            pricing: None,
        })
        .collect();
    (!speeds.is_empty()).then_some(speeds)
}

fn speed_of(tier: &str) -> &str {
    if tier == PRIORITY_TIER { FAST } else { tier }
}

/// The backend tier of a speed [`speed_tiers`] listed.
pub fn tier_of(speed: &str) -> &str {
    if speed == FAST { PRIORITY_TIER } else { speed }
}

#[derive(Debug, Deserialize)]
struct ReasoningLevel {
    effort: String,
    #[serde(default)]
    description: Option<String>,
}

fn provider_error(code: &str, message: impl Into<String>) -> Error {
    Error::Remote {
        code: format!("provider/{code}"),
        message: message.into(),
        stacktrace: None,
    }
}

fn default_resolve() -> ProviderResolveResponse {
    ProviderResolveResponse {
        configured: false,
        source: CredentialSource::None,
        credential: None,
        api_url: None,
        max_tokens: None,
    }
}

/// Turn the configured Responses endpoint into its sibling models endpoint.
fn models_url(api_url: &str) -> Result<reqwest::Url, Error> {
    let mut url = reqwest::Url::parse(api_url)
        .map_err(|e| provider_error("invalid_models_url", e.to_string()))?;
    let path = url.path().trim_end_matches('/');
    let base = path.strip_suffix("/responses").unwrap_or(path);
    url.set_path(&format!("{base}/models"));
    url.set_query(None);
    url.set_fragment(None);
    url.query_pairs_mut()
        .append_pair("client_version", CODEX_COMPAT_VERSION);
    Ok(url)
}

/// Modes of the Codex app the catalog lists beside the efforts. `ultra`
/// ("automatic task delegation") the Responses API rejects with `Invalid value:
/// 'ultra'`. For `persistent` the app sends another word and brings its own
/// instructions, deadline and clock tool; the API has it as a setting of its own
/// and no effort. Any other level goes through, also one nobody here knows.
const APP_MODES: [&str; 2] = ["ultra", "persistent"];

fn map_models(mut remote: Vec<CodexModel>) -> Vec<Model> {
    remote.sort_by(|a, b| a.priority.cmp(&b.priority).then(a.slug.cmp(&b.slug)));
    let mut seen = HashSet::new();
    remote
        .into_iter()
        .filter(|model| model.visibility == "list")
        .filter(|model| !model.slug.trim().is_empty())
        .filter(|model| seen.insert(model.slug.clone()))
        .map(|mut model| {
            model
                .supported_reasoning_levels
                .retain(|level| !APP_MODES.contains(&level.effort.as_str()));
            let supports_thinking = !model.supported_reasoning_levels.is_empty();
            let supports_xhigh = model
                .supported_reasoning_levels
                .iter()
                .any(|level| level.effort == "xhigh");
            let reasoning_efforts = (!model.supported_reasoning_levels.is_empty()).then(|| {
                model
                    .supported_reasoning_levels
                    .iter()
                    .map(|level| ReasoningEffort {
                        effort: level.effort.clone(),
                        description: level.description.clone(),
                        default: model.default_reasoning_level.as_ref() == Some(&level.effort),
                    })
                    .collect()
            });
            let speeds = speed_tiers(&model.service_tiers);
            let supports_vision = model
                .input_modalities
                .iter()
                .any(|modality| modality == "image");
            Model {
                id: format!("codex/{}", model.slug),
                provider: PROVIDER_ID.to_string(),
                display_name: Some(format!("{} (Codex)", model.display_name)),
                // `context_window` is the Codex CLI's default working window
                // (272K); the backend accepts input up to ~922K on current
                // models, so the catalog's override ceiling is the real limit
                // we can safely advertise.
                context_window: model
                    .max_context_window
                    .or(model.context_window)
                    .unwrap_or(DEFAULT_CONTEXT_WINDOW),
                max_output_tokens: model.max_output_tokens.unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS),
                input_limit: None,
                supports_thinking: Some(supports_thinking),
                supports_xhigh: Some(supports_xhigh),
                supports_thinking_off: supports_thinking.then(|| {
                    model
                        .supported_reasoning_levels
                        .iter()
                        .any(|level| level.effort == "none")
                }),
                reasoning_efforts,
                supports_tools: Some(true),
                supports_vision: Some(supports_vision),
                supports_cache: Some(true),
                supports_structured_output: None,
                thinking_budgets: None,
                pricing: None,
                speeds,
                inputs: None,
                speech: None,
            }
        })
        .collect()
}

async fn fetch_catalog(
    http: &reqwest::Client,
    cfg: &CodexBackendConfig,
) -> Result<FetchedCatalog, Error> {
    let url = models_url(&cfg.api_url)?;
    let mut request = http.get(url);
    for (name, value) in build_backend_headers(cfg) {
        request = request.header(name, value);
    }
    let response = request
        .send()
        .await
        .map_err(|e| provider_error("models_fetch_failed", e.to_string()))?;
    let status = response.status();
    let etag = response
        .headers()
        .get(ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let body = response
        .bytes()
        .await
        .map_err(|e| provider_error("models_body_failed", e.to_string()))?;
    if !status.is_success() {
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(provider_error(
                "models_auth_expired",
                "Codex rejected the current session.",
            ));
        }
        let text = String::from_utf8_lossy(&body);
        return Err(provider_error(
            "models_http_error",
            format!("Codex models endpoint returned {status}: {text}"),
        ));
    }
    let response: ModelsResponse = serde_json::from_slice(&body).map_err(|e| {
        provider_error(
            "bad_models_response",
            format!("failed to decode Codex models response: {e}"),
        )
    })?;
    let models = map_models(response.models);
    if models.is_empty() {
        return Err(provider_error(
            "empty_models_catalog",
            "Codex models endpoint returned no picker-visible models; keeping the last known catalog",
        ));
    }
    Ok(FetchedCatalog { models, etag })
}

/// The catalog of the one who asks, with one retry when their token can be
/// renewed.
pub(crate) async fn catalog(
    http: &reqwest::Client,
    auth: &CallAuth,
    resolved: &ProviderResolveResponse,
) -> Result<FetchedCatalog, Error> {
    let credential = auth.resolve(None).await.map_err(|e| e.into_bus())?;
    let cfg = build_backend_config(resolved, credential.as_ref().map(|c| &c.value))
        .map_err(|e| provider_error("models_not_configured", e.to_string()))?;
    match fetch_catalog(http, &cfg).await {
        Err(Error::Remote { ref code, .. }) if code == "provider/models_auth_expired" => {
            let fresh = auth
                .resolve(Some(&cfg.access_token))
                .await
                .map_err(|e| e.into_bus())?;
            let fresh_cfg = build_backend_config(resolved, fresh.as_ref().map(|c| &c.value))
                .map_err(|e| provider_error("models_not_configured", e.to_string()))?;
            if fresh.as_ref().is_none_or(|fresh| !auth.renewed(fresh)) {
                return Err(provider_error(
                    "models_auth_expired",
                    "Codex rejected the current session. Sign in again.",
                ));
            }
            fetch_catalog(http, &fresh_cfg).await
        }
        result => result,
    }
}

/// Fetch and reconcile the complete provider catalog.
///
/// `force_reconcile` is required after router registration/restart because the
/// router may need its persisted slice restored even when the upstream ETag is
/// unchanged. Periodic refreshes can skip an unchanged ETag.
pub async fn refresh_models(
    iii: &IIIClient,
    http: &reqwest::Client,
    refresh_state: &CatalogRefreshState,
    force_reconcile: bool,
    auth: &CodexAuth,
) -> Result<usize, Error> {
    // Serialize refreshes so a slower older response cannot overwrite a newer one.
    let mut snapshot = refresh_state.snapshot.lock().await;
    let token = registration_state::load_token(iii).await;
    let resolved = router_client::resolve(iii, token.as_deref())
        .await
        .unwrap_or_else(|_| default_resolve());
    // One catalog for the provider: the default account's.
    let auth = auth.on(None).await.map_err(|e| e.into_bus())?;
    let fetched = catalog(http, &auth, &resolved).await?;

    if !force_reconcile
        && fetched.etag.is_some()
        && snapshot.as_ref().and_then(|current| current.etag.as_ref()) == fetched.etag.as_ref()
    {
        return Ok(snapshot.as_ref().map_or(fetched.models.len(), |s| s.count));
    }

    let count = fetched.models.len();
    router_client::reconcile(iii, fetched.models, token.as_deref()).await?;
    *snapshot = Some(CatalogSnapshot {
        etag: fetched.etag,
        count,
    });
    Ok(count)
}

/// Input of `provider::openai-codex::refresh_models`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct RefreshModelsRequest {
    /// The router asks by itself, as it does every so often: the answer is what
    /// this worker read last, since it asks Codex every three minutes anyway.
    #[serde(default)]
    pub timed: bool,
}

pub fn make_refresh_models(
    iii: IIIClient,
    http: reqwest::Client,
    refresh_state: Arc<CatalogRefreshState>,
    auth: CodexAuth,
) -> impl Fn(RefreshModelsRequest) -> BoxFuture<'static, Result<RefreshModelsResponse, Error>>
+ Send
+ Sync
+ 'static {
    move |req: RefreshModelsRequest| {
        let (iii, http, refresh_state, auth) = (
            iii.clone(),
            http.clone(),
            refresh_state.clone(),
            auth.clone(),
        );
        Box::pin(async move {
            let count = match refresh_state.known(&req).await {
                Some(count) => count,
                None => refresh_models(&iii, &http, &refresh_state, true, &auth).await?,
            };
            Ok(RefreshModelsResponse { ok: true, count })
        })
    }
}

/// Keep the provider catalog aligned with Codex while the worker is running.
pub async fn refresh_models_periodically(
    iii: IIIClient,
    http: reqwest::Client,
    refresh_state: Arc<CatalogRefreshState>,
    auth: CodexAuth,
) {
    loop {
        tokio::time::sleep(MODELS_REFRESH_INTERVAL).await;
        match refresh_models(&iii, &http, &refresh_state, false, &auth).await {
            Ok(count) => {
                println!("[provider-openai-codex] periodic catalog refresh: {count} models")
            }
            Err(e) => eprintln!(
                "[provider-openai-codex] periodic catalog refresh failed ({e}); keeping last known catalog"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::oneshot;

    fn model(slug: &str, visibility: &str, priority: i32) -> CodexModel {
        CodexModel {
            slug: slug.into(),
            display_name: slug.into(),
            visibility: visibility.into(),
            priority,
            context_window: Some(272_000),
            max_context_window: Some(872_000),
            max_output_tokens: None,
            supported_reasoning_levels: vec![ReasoningLevel {
                effort: "xhigh".into(),
                description: Some("Extra high reasoning depth".into()),
            }],
            default_reasoning_level: None,
            input_modalities: vec!["text".into(), "image".into()],
            service_tiers: vec![],
        }
    }

    // Prevents: Codex asked twice, by this worker's timer and by the router's.
    #[tokio::test]
    async fn only_a_round_of_the_routers_gets_what_was_read_last() {
        let request = |value| -> RefreshModelsRequest { serde_json::from_value(value).unwrap() };
        let timed = request(serde_json::json!({ "timed": true }));
        let state = CatalogRefreshState::default();
        assert_eq!(state.known(&timed).await, None, "nothing was read yet");
        *state.snapshot.lock().await = Some(CatalogSnapshot {
            etag: None,
            count: 7,
        });
        assert_eq!(state.known(&timed).await, Some(7));
        let pressed = request(serde_json::json!({}));
        assert_eq!(state.known(&pressed).await, None, "somebody asked");
    }

    #[test]
    fn service_tiers_are_the_speeds_to_choose_from() {
        let rows: ModelsResponse = serde_json::from_value(serde_json::json!({
            "models": [
                {
                    "slug": "gpt-fast", "display_name": "GPT Fast", "visibility": "list",
                    "service_tiers": [
                        { "id": "default", "name": "Standard" },
                        { "id": "priority", "name": "Fast", "description": "2x speed, increased usage" },
                        { "id": "ultrafast", "name": "Ultrafast" }
                    ]
                },
                { "slug": "gpt-plain", "display_name": "GPT Plain", "visibility": "list", "service_tiers": [] },
                { "slug": "gpt-old", "display_name": "GPT Old", "visibility": "list" }
            ]
        }))
        .unwrap();
        let models = map_models(rows.models);
        let fast = models.iter().find(|m| m.id == "codex/gpt-fast").unwrap();
        let tiers = fast.speeds.as_ref().unwrap();
        assert_eq!(tiers[0].speed, "fast");
        assert_eq!(
            tiers[0].description.as_deref(),
            Some("2x speed, increased usage")
        );
        assert!(tiers[0].pricing.is_none());
        assert_eq!((tiers.len(), tiers[1].speed.as_str()), (2, "ultrafast"));
        let sent = tiers.iter().map(|tier| tier_of(&tier.speed));
        assert_eq!(sent.collect::<Vec<_>>(), ["priority", "ultrafast"]);
        for id in ["codex/gpt-plain", "codex/gpt-old"] {
            assert!(
                models.iter().find(|m| m.id == id).unwrap().speeds.is_none(),
                "{id}"
            );
        }
    }

    #[test]
    fn dynamic_mapping_filters_hidden_sorts_and_namespaces() {
        let mut first = model("new-first", "list", 1);
        first.supported_reasoning_levels.push(ReasoningLevel {
            effort: "high".into(),
            description: Some("Greater reasoning depth".into()),
        });
        let models = map_models(vec![
            model("old-hidden", "hide", 0),
            model("new-second", "list", 2),
            first,
        ]);
        assert_eq!(
            models
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>(),
            vec!["codex/new-first", "codex/new-second"]
        );
        assert_eq!(models[0].context_window, 872_000);
        assert_eq!(models[0].supports_xhigh, Some(true));
        assert_eq!(models[0].supports_vision, Some(true));
        assert_eq!(
            models[0].reasoning_efforts.as_deref(),
            Some(
                [
                    ReasoningEffort {
                        effort: "xhigh".into(),
                        description: Some("Extra high reasoning depth".into()),
                        default: false,
                    },
                    ReasoningEffort {
                        effort: "high".into(),
                        description: Some("Greater reasoning depth".into()),
                        default: false,
                    },
                ]
                .as_slice(),
            )
        );
    }

    /// The catalog lists `ultra` and `persistent` beside the efforts. They are
    /// modes of the Codex app, not efforts of the Responses API (it answers
    /// `Invalid value: 'ultra'`), so neither becomes a slider stop. `warp` is a
    /// level nobody knows: it stays, where the catalog has it.
    #[test]
    fn modes_of_the_app_are_dropped_from_the_ladder() {
        let mut terra = model("gpt-5.6-terra", "list", 1);
        terra.supported_reasoning_levels = ["low", "warp", "xhigh", "max", "ultra", "persistent"]
            .into_iter()
            .map(|effort| ReasoningLevel {
                effort: effort.into(),
                description: None,
            })
            .collect();
        terra.default_reasoning_level = Some("warp".into());
        let models = map_models(vec![terra]);
        let efforts: Vec<(&str, bool)> = models[0]
            .reasoning_efforts
            .as_deref()
            .unwrap()
            .iter()
            .map(|effort| (effort.effort.as_str(), effort.default))
            .collect();
        assert_eq!(
            efforts,
            [
                ("low", false),
                ("warp", true),
                ("xhigh", false),
                ("max", false)
            ]
        );
        assert_eq!(models[0].supports_xhigh, Some(true));
    }

    #[test]
    fn astra_is_kept_only_when_picker_visible() {
        let listed = map_models(vec![model("gpt-6-astra", "list", 1)]);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "codex/gpt-6-astra");
        assert_eq!(
            listed[0].display_name.as_deref(),
            Some("gpt-6-astra (Codex)")
        );

        let hidden = map_models(vec![model("gpt-6-astra", "hide", 1)]);
        assert!(
            hidden.is_empty(),
            "hidden Astra must not reach the router catalog"
        );
    }

    #[test]
    fn context_window_is_the_override_ceiling_else_the_default_window() {
        let models = map_models(vec![model("gpt-6-astra", "list", 1)]);
        assert_eq!(models[0].context_window, 872_000);

        let mut no_ceiling = model("gpt-6-astra", "list", 1);
        no_ceiling.max_context_window = None;
        let models = map_models(vec![no_ceiling]);
        assert_eq!(models[0].context_window, 272_000);
    }

    #[test]
    fn models_url_replaces_responses_and_sets_compat_version() {
        let url = models_url("https://chatgpt.com/backend-api/codex/responses").unwrap();
        assert_eq!(
            url.as_str(),
            format!(
                "https://chatgpt.com/backend-api/codex/models?client_version={CODEX_COMPAT_VERSION}"
            )
        );
    }

    async fn stub(body: String) -> (String, oneshot::Receiver<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (request_tx, request_rx) = oneshot::channel();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = vec![0; 16 * 1024];
            let read = socket.read(&mut buffer).await.unwrap();
            let request = String::from_utf8_lossy(&buffer[..read]).to_string();
            let _ = request_tx.send(request);
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\netag: \"catalog-1\"\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.unwrap();
        });
        (
            format!("http://{addr}/backend-api/codex/responses"),
            request_rx,
        )
    }

    #[tokio::test]
    async fn fetches_authenticated_dynamic_catalog() {
        let body = serde_json::json!({
            "models": [{
                "slug": "future-model",
                "display_name": "Future Model",
                "visibility": "list",
                "priority": 1,
                "context_window": 300000,
                "supported_reasoning_levels": [{"effort": "xhigh"}],
                "input_modalities": ["text", "image"],
                "supported_in_api": false
            }]
        })
        .to_string();
        let (api_url, request_rx) = stub(body).await;
        let cfg = CodexBackendConfig {
            access_token: "at".into(),
            account_id: "acc-1".into(),
            api_url,
        };
        let fetched = fetch_catalog(&reqwest::Client::new(), &cfg).await.unwrap();
        assert_eq!(fetched.etag.as_deref(), Some("\"catalog-1\""));
        assert_eq!(fetched.models[0].id, "codex/future-model");

        let request = request_rx.await.unwrap().to_ascii_lowercase();
        assert!(request.contains(&format!(
            "get /backend-api/codex/models?client_version={CODEX_COMPAT_VERSION} http/1.1"
        )));
        assert!(request.contains("authorization: bearer at"));
        assert!(request.contains("chatgpt-account-id: acc-1"));
        assert!(request.contains(&format!("version: {CODEX_COMPAT_VERSION}")));
        assert!(request.contains("originator: codex_cli_rs"));
        assert!(!request.contains("openai-beta:"));
        assert!(!request.contains("text/event-stream"));
    }

    #[tokio::test]
    async fn rejects_empty_visible_catalog() {
        let body = serde_json::json!({
            "models": [{
                "slug": "hidden-model",
                "display_name": "Hidden",
                "visibility": "hide"
            }]
        })
        .to_string();
        let (api_url, _request_rx) = stub(body).await;
        let cfg = CodexBackendConfig {
            access_token: "at".into(),
            account_id: "acc-1".into(),
            api_url,
        };
        let error = fetch_catalog(&reqwest::Client::new(), &cfg)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("no picker-visible models"));
    }
}
