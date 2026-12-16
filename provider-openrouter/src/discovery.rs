//! Live model discovery: `GET /api/v1/models` is the source of truth for the
//! whole catalog slice — ids AND metadata, since OpenRouter's listing is
//! self-describing (see [`crate::catalog`]). Admission keeps the slice
//! harness-usable instead of mirroring all of OpenRouter: a model must accept
//! function tools (the agent loop is unusable without them) and emit text
//! (drops image/audio/video generators). Everything admitted is reconciled
//! through the router's single write path.
use crate::catalog::{model_from_row, priority_tier, upstream_id};
use crate::config::DEFAULT_API_URL;
use crate::errors::upstream_unavailable;
use crate::{router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::types::model::{Model, SpeedTier};
use llm_router::types::router::{RefreshModelsRequest, RefreshModelsResponse};
use serde_json::Value;

/// Derive the models endpoint from the configured completions endpoint
/// (`…/api/v1/chat/completions` → `…/api/v1/models`).
/// `None` for any other shape: guessing a host would send the operator's key
/// somewhere they did not configure.
pub fn models_url(api_url: &str) -> Option<String> {
    api_url
        .split(['?', '#'])
        .next()?
        .trim_end_matches('/')
        .strip_suffix("/chat/completions")
        .map(|base| format!("{base}/models"))
}

fn str_array(v: Option<&Value>) -> impl Iterator<Item = &str> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// Harness-usable models only: function tools + text output, reachable over
/// the Chat Completions endpoint this provider speaks. OpenRouter lists
/// hundreds of models; the ones that cannot drive an agent loop (no `tools`
/// support), produce no text (image/audio generators, embedders), or are
/// batch-endpoint-only would be dead rows in the picker. `:batch` variants
/// carry chat-identical metadata — the id suffix is the only signal — and a
/// chat call to one returns 404 "only available through the Batch API".
pub fn admit(row: &Value) -> bool {
    let batch_only = row
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| id.ends_with(":batch"));
    let has_tools = str_array(row.get("supported_parameters")).any(|p| p == "tools");
    let text_out = str_array(row.pointer("/architecture/output_modalities")).any(|m| m == "text");
    !batch_only && has_tools && text_out
}

pub fn parse_live_models(json: &Value) -> Vec<Model> {
    json.get("data")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter(|row| admit(row))
                .filter_map(model_from_row)
                .collect()
        })
        .unwrap_or_default()
}

enum FetchOutcome {
    Ok(Vec<Model>),
    AuthFailed,
    Transient(String),
}

async fn fetch_live_models(
    http: &reqwest::Client,
    url: &str,
    credential_value: &str,
) -> FetchOutcome {
    let req = http
        .get(url)
        .header("authorization", format!("Bearer {credential_value}"));
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => return FetchOutcome::Transient(format!("models fetch failed: {e}")),
    };
    let status = resp.status().as_u16();
    if status == 401 || status == 403 {
        return FetchOutcome::AuthFailed;
    }
    if !(200..300).contains(&status) {
        return FetchOutcome::Transient(format!("models fetch http {status}"));
    }
    match resp.json::<Value>().await {
        Ok(v) => FetchOutcome::Ok(parse_live_models(&v)),
        Err(e) => FetchOutcome::Transient(format!("models response not json: {e}")),
    }
}

/// How many endpoint probes run at once, and how long each may take.
const PROBE_CONCURRENCY: usize = 16;
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// `…/api/v1/models` + an OpenRouter id → that model's endpoints listing.
pub fn endpoints_url(models_url: &str, upstream: &str) -> String {
    format!("{}/{upstream}/endpoints", models_url.trim_end_matches('/'))
}

/// The last tier each model's probe found (`None`: no priority endpoint).
/// A probe that fails or is throttled keeps the model's last answer instead
/// of dropping Fast until the next refresh; a fresh process starts empty.
type TierCache = std::sync::Mutex<std::collections::HashMap<String, Option<SpeedTier>>>;

fn tier_cache() -> &'static TierCache {
    static CACHE: std::sync::OnceLock<TierCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Give each model the tier the cache holds for it.
fn apply_cached_tiers(models: &mut [Model]) {
    let cache = tier_cache().lock().expect("tier cache");
    for model in models.iter_mut() {
        if let Some(tier) = cache.get(&model.id) {
            model.speeds = tier.clone().map(|tier| vec![tier]);
        }
    }
}

/// Fold probe answers into the cache (`None` = the probe failed: the cached
/// answer stands). True when any model's tier changed.
fn fold_probe_answers(found: Vec<(String, Option<Option<SpeedTier>>)>) -> bool {
    let mut cache = tier_cache().lock().expect("tier cache");
    let mut changed = false;
    for (id, tier) in found {
        if let Some(tier) = tier
            && cache.get(&id) != Some(&tier)
        {
            cache.insert(id, tier);
            changed = true;
        }
    }
    changed
}

/// One model's endpoints listing → `Some(tier)` (its priority tier, if any),
/// or `None` when the probe failed.
async fn probe_endpoints(
    (id, req): (String, reqwest::RequestBuilder),
) -> (String, Option<Option<SpeedTier>>) {
    let found = match req.send().await {
        Ok(resp) if resp.status().is_success() => {
            resp.json::<Value>().await.ok().map(|v| priority_tier(&v))
        }
        _ => None,
    };
    (id, found)
}

/// Probe every model's endpoints (the models listing does not say which
/// have a priority endpoint) and fold the answers into the cache. True when
/// any model's tier changed.
async fn probe_speed_tiers(
    http: &reqwest::Client,
    models_url: &str,
    credential_value: &str,
    models: &[Model],
) -> bool {
    use futures::StreamExt;
    let requests: Vec<(String, reqwest::RequestBuilder)> = models
        .iter()
        .map(|model| {
            let req = http
                .get(endpoints_url(models_url, upstream_id(&model.id)))
                .header("authorization", format!("Bearer {credential_value}"))
                .timeout(PROBE_TIMEOUT);
            (model.id.clone(), req)
        })
        .collect();
    let found: Vec<(String, Option<Option<SpeedTier>>)> =
        futures::stream::iter(requests.into_iter().map(probe_endpoints))
            .buffer_unordered(PROBE_CONCURRENCY)
            .collect()
            .await;
    fold_probe_answers(found)
}

/// The refresh flow; returns the reconciled slice size.
pub async fn refresh_models(iii: &IIIClient, http: &reqwest::Client) -> Result<usize, Error> {
    let token = state::load_token(iii).await;
    let resolved = router_client::resolve(iii, token.as_deref()).await?;

    let Some(credential) = resolved.credential else {
        // Key removed: prune the slice so the picker reflects removal
        // instead of showing stale, unusable rows.
        router_client::reconcile(iii, vec![], token.as_deref()).await?;
        return Ok(0);
    };
    let credential_value = crate::config::credential_parts(&credential);

    let api_url = resolved
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_API_URL);
    let Some(url) = models_url(api_url) else {
        return Err(upstream_unavailable(
            "no models endpoint for the configured api_url: it must end in /chat/completions",
        ));
    };
    match fetch_live_models(http, &url, credential_value).await {
        FetchOutcome::Ok(mut models) => {
            // The slice lands at once with the tiers already known; the
            // per-model endpoint probes run behind it and reconcile again
            // only when a tier changed, so the picker never waits on them.
            apply_cached_tiers(&mut models);
            let count = models.len();
            router_client::reconcile(iii, models.clone(), token.as_deref()).await?;
            let (iii, http, credential) = (iii.clone(), http.clone(), credential_value.to_string());
            tokio::spawn(async move {
                if probe_speed_tiers(&http, &url, &credential, &models).await {
                    apply_cached_tiers(&mut models);
                    if let Err(error) =
                        router_client::reconcile(&iii, models, token.as_deref()).await
                    {
                        tracing::warn!(%error, "openrouter: reconcile after the speed-tier probe failed");
                    }
                }
            });
            Ok(count)
        }
        FetchOutcome::AuthFailed => {
            // Revoked/invalid key: the models are genuinely unusable.
            router_client::reconcile(iii, vec![], token.as_deref()).await?;
            Ok(0)
        }
        // Blip: keep the previous slice (spec § reconcile-to-empty guidance).
        FetchOutcome::Transient(msg) => Err(upstream_unavailable(msg)),
    }
}

pub fn make_refresh_models(
    iii: IIIClient,
    http: reqwest::Client,
) -> impl Fn(RefreshModelsRequest) -> BoxFuture<'static, Result<RefreshModelsResponse, Error>>
+ Send
+ Sync
+ 'static {
    move |_req: RefreshModelsRequest| {
        let (iii, http) = (iii.clone(), http.clone());
        Box::pin(async move {
            let count = refresh_models(&iii, &http).await?;
            Ok(RefreshModelsResponse { ok: true, count })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(id: &str, params: &[&str], out_modalities: &[&str]) -> Value {
        json!({
            "id": id,
            "supported_parameters": params,
            "architecture": { "output_modalities": out_modalities }
        })
    }

    #[test]
    fn a_failed_probe_keeps_the_last_known_tier() {
        let tier = SpeedTier {
            speed: "fast".into(),
            description: None,
            pricing: None,
        };
        let id = "openrouter/test/cache-model".to_string();
        assert!(fold_probe_answers(vec![(
            id.clone(),
            Some(Some(tier.clone()))
        )]));
        // A failed probe changes nothing; the same answer again is no change.
        assert!(!fold_probe_answers(vec![(id.clone(), None)]));
        assert!(!fold_probe_answers(vec![(
            id.clone(),
            Some(Some(tier.clone()))
        )]));
        let mut models = vec![Model {
            id: id.clone(),
            ..crate::catalog::model_from_row(&serde_json::json!({ "id": "test/cache-model" }))
                .unwrap()
        }];
        apply_cached_tiers(&mut models);
        assert_eq!(models[0].speeds.as_deref(), Some(&[tier][..]));
        // A probe that finds no priority endpoint clears it.
        assert!(fold_probe_answers(vec![(id, Some(None))]));
        apply_cached_tiers(&mut models);
        assert!(models[0].speeds.is_none());
    }

    #[test]
    fn endpoints_url_hangs_off_the_models_url() {
        assert_eq!(
            endpoints_url(
                "https://openrouter.ai/api/v1/models",
                "anthropic/claude-opus-5.5"
            ),
            "https://openrouter.ai/api/v1/models/anthropic/claude-opus-5.5/endpoints"
        );
    }

    #[test]
    fn models_url_derives_from_completions_endpoint() {
        assert_eq!(
            models_url("https://openrouter.ai/api/v1/chat/completions"),
            Some("https://openrouter.ai/api/v1/models".into())
        );
        assert_eq!(
            models_url("http://127.0.0.1:9999/v1/chat/completions"),
            Some("http://127.0.0.1:9999/v1/models".into())
        );
        assert_eq!(
            models_url("https://proxy.example/v1/chat/completions/"),
            Some("https://proxy.example/v1/models".into())
        );
        assert_eq!(
            models_url("https://proxy.example/v1/chat/completions?beta=true"),
            Some("https://proxy.example/v1/models".into())
        );
        // Never another host: the request carries the operator's key.
        for api_url in [
            "https://proxy.example/custom",
            "https://proxy.example/custom#/chat/completions",
            "https://proxy.example/v1",
            "",
        ] {
            assert_eq!(models_url(api_url), None, "{api_url}");
        }
    }

    #[test]
    fn admission_requires_tools_and_text_output() {
        assert!(admit(&row(
            "anthropic/claude-x",
            &["tools", "reasoning"],
            &["text"]
        )));
        // no tools support → dead in the agent loop
        assert!(!admit(&row(
            "vendor/story-teller",
            &["temperature"],
            &["text"]
        )));
        // image generator → no text out
        assert!(!admit(&row("vendor/painter", &["tools"], &["image"])));
        // missing metadata → not admitted
        assert!(!admit(&json!({ "id": "vendor/bare" })));
        // batch-endpoint-only variant → 404 on chat completions, dead row
        assert!(!admit(&row(
            "anthropic/claude-x:batch",
            &["tools"],
            &["text"]
        )));
        // other variant suffixes stay admitted
        assert!(admit(&row(
            "meta-llama/llama-x:free",
            &["tools"],
            &["text"]
        )));
    }

    #[test]
    fn parses_rows_applying_admission_and_prefix() {
        let listing = json!({ "data": [
            row("anthropic/claude-x", &["tools"], &["text"]),
            row("openai/gpt-x", &["tools", "structured_outputs"], &["text"]),
            row("vendor/painter", &["tools"], &["image"]),
            { "id": "", "supported_parameters": ["tools"],
              "architecture": { "output_modalities": ["text"] } },
        ]});
        let ids: Vec<String> = parse_live_models(&listing)
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(
            ids,
            ["openrouter/anthropic/claude-x", "openrouter/openai/gpt-x"]
        );
    }

    #[test]
    fn missing_or_malformed_data_yields_empty() {
        assert!(parse_live_models(&json!({})).is_empty());
        assert!(parse_live_models(&json!({ "data": "nope" })).is_empty());
    }
}
