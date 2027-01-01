//! Catalog reconcile. DeepSeek's `GET /models` is the source of truth for the
//! models, their names, limits and effort levels; the local table (curated.rs)
//! adds what it leaves open, the prices above all. The slice goes through the
//! router's single write path.
//! The configured credential gates the slice — no key → empty catalog, so the
//! picker never shows unusable rows.
use crate::config::{DEFAULT_API_URL, credential_parts};
use crate::curated::enrich;
use crate::errors::upstream_unavailable;
use crate::{router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::provider_scaffold::endpoint_count::sibling_url;
use llm_router::provider_scaffold::listed;
use llm_router::types::model::Model;
use llm_router::types::router::{RefreshModelsRequest, RefreshModelsResponse};
use serde_json::Value;

/// Derive the models endpoint from the generation endpoint. DeepSeek's
/// OpenAI surface is rooted at the bare host (`/chat/completions`,
/// `/models`), so the same sibling rule serves custom `/v1/…` gateways.
/// `None` for any other shape: guessing a host would send the operator's key
/// somewhere they did not configure.
pub fn models_url(api_url: &str) -> Option<String> {
    sibling_url(api_url, &["/chat/completions"], "models")
}

/// What the row says, over the local table.
fn from_row(id: &str, row: &Value) -> Model {
    let mut model = enrich(id);
    listed::read(&mut model, row);
    if let Some(efforts) = listed::efforts(row).filter(|efforts| !efforts.is_empty()) {
        // Its levels are those of thinking switched on, and `thinking` is the
        // switch. `thinking_level: xhigh` is its `max` (`reasoning.rs`).
        model.supports_thinking_off = Some(true);
        model.supports_xhigh = Some(efforts.iter().any(|level| level.effort == "max"));
    }
    // This worker's wire carries text only, whatever the model reads.
    model.supports_vision = Some(false);
    model
}

/// `{ "data": [ { "id": … } ] }` → catalog rows. Ids are taken
/// verbatim: DeepSeek serves chat models only, so there is no modality to
/// filter out.
pub fn parse_live_models(json: &Value) -> Vec<Model> {
    json.get("data")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let id = row.get("id").and_then(Value::as_str)?;
                    (!id.is_empty()).then(|| from_row(id, row))
                })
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
    match fetch_live_models(http, &url, credential_parts(&credential)).await {
        FetchOutcome::Ok(models) => {
            let count = models.len();
            router_client::reconcile(iii, models, token.as_deref()).await?;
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

    #[test]
    fn models_url_is_the_sibling_of_the_generation_endpoint() {
        assert_eq!(
            models_url(DEFAULT_API_URL),
            Some("https://api.deepseek.com/models".into())
        );
        assert_eq!(
            models_url("https://api.deepseek.com/chat/completions/"),
            Some("https://api.deepseek.com/models".into())
        );
        assert_eq!(
            models_url("http://127.0.0.1:9999/v1/chat/completions"),
            Some("http://127.0.0.1:9999/v1/models".into())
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
            "https://chat/completions",
            "",
        ] {
            assert_eq!(models_url(api_url), None, "{api_url}");
        }
    }

    #[test]
    fn live_ids_are_enriched_and_malformed_rows_skipped() {
        let json = serde_json::json!({
            "object": "list",
            "data": [
                { "id": "deepseek-flash", "object": "model", "owned_by": "deepseek" },
                { "id": "", "object": "model" },
                { "object": "model" },
            ]
        });
        let models = parse_live_models(&json);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["deepseek-flash"]);
        // The live id is `deepseek-flash`; a row keyed on the retired
        // `deepseek-v4-flash` left flash on the 65K/8K unknown-model defaults.
        assert_eq!(models[0].context_window, 1_000_000);
        assert_eq!(
            models[0].display_name.as_deref(),
            Some("DeepSeek V4.1 Flash")
        );
    }

    #[test]
    fn unknown_ids_survive_discovery_with_defaults() {
        // A model DeepSeek ships before this table is updated must still be
        // routable — the row degrades, it never disappears.
        let json = serde_json::json!({ "data": [{ "id": "deepseek-v5-pro" }] });
        let models = parse_live_models(&json);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "deepseek-v5-pro");
        assert_eq!(models[0].context_window, 65_536);
    }

    #[test]
    fn missing_or_malformed_data_yields_empty() {
        assert!(parse_live_models(&serde_json::json!({})).is_empty());
        assert!(parse_live_models(&serde_json::json!({ "data": "nope" })).is_empty());
    }

    // The row is the example of DeepSeek's documentation with a level nobody
    // knows. Prevents: a new model on the 65K defaults, with no level to pick.
    #[test]
    fn what_a_row_says_wins_and_a_new_model_needs_no_table() {
        let json = serde_json::json!({ "data": [{
            "id": "deepseek-v5-pro", "name": "DeepSeek-V5-Pro",
            "context_window": 1_048_576, "max_output_tokens": 393_216,
            "input_modalities": ["text", "image"],
            "effort": { "supported_levels": ["low", "warp", "max"], "default_level": "warp" },
        }] });
        let model = parse_live_models(&json).remove(0);
        assert_eq!(model.display_name.as_deref(), Some("DeepSeek-V5-Pro"));
        assert_eq!(
            (model.context_window, model.max_output_tokens),
            (1_048_576, 393_216)
        );
        let efforts = model.reasoning_efforts.unwrap();
        let efforts: Vec<_> = efforts
            .iter()
            .map(|e| (e.effort.as_str(), e.default))
            .collect();
        assert_eq!(efforts, [("low", false), ("warp", true), ("max", false)]);
        assert_eq!(model.supports_thinking_off, Some(true));
        assert_eq!(model.supports_xhigh, Some(true));
        assert_eq!(model.supports_vision, Some(false));
    }
}
