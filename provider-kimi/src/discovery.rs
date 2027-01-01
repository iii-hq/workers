//! Live model discovery: `GET /v1/models` is the source of truth for the
//! catalog's id list — without the non-chat kinds, enriched with
//! the local metadata table (for what a row leaves open), and
//! reconciled through the router's single write path.
use crate::config::DEFAULT_API_URL;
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
use std::collections::HashSet;

/// Derive the models endpoint from the configured completions endpoint
/// (`…/v1/chat/completions` → `…/v1/models`).
/// `None` for any other shape: guessing a host would send the operator's key
/// somewhere they did not configure.
pub fn models_url(api_url: &str) -> Option<String> {
    sibling_url(api_url, &["/chat/completions"], "models")
}

/// Everything Moonshot lists but the non-chat kinds, so that a family with a
/// new name shows too.
pub fn is_chat_model(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    const NON_CHAT: [&str; 2] = ["embed", "rerank"];
    !NON_CHAT.iter().any(|term| lower.contains(term))
}

/// What a row says (window, images, no thinking) goes over the local table.
pub fn parse_live_models(json: &Value) -> Vec<Model> {
    let rows = json.get("data").and_then(Value::as_array);
    let mut seen = HashSet::new();
    (rows.into_iter().flatten())
        .filter_map(|row| {
            let id = row.get("id").and_then(Value::as_str)?;
            if id.is_empty() || !is_chat_model(id) || !seen.insert(id) {
                return None;
            }
            let mut model = enrich(id);
            listed::read(&mut model, row);
            Some(model)
        })
        .collect()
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
    fn models_url_derives_from_completions_endpoint() {
        assert_eq!(
            models_url("https://api.moonshot.ai/v1/chat/completions"),
            Some("https://api.moonshot.ai/v1/models".into())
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
            "https://chat/completions",
            "",
        ] {
            assert_eq!(models_url(api_url), None, "{api_url}");
        }
    }

    #[test]
    fn only_the_non_chat_kinds_are_left_out() {
        assert!(is_chat_model("kimi-k2-0905-preview"));
        assert!(is_chat_model("kimi-latest"));
        assert!(is_chat_model("kimi-thinking-preview"));
        assert!(is_chat_model("moonshot-v1-128k"));
        assert!(is_chat_model("moonshot-v1-8k-vision-preview"));
        assert!(is_chat_model("novel-1"));
        assert!(!is_chat_model("text-embedding-3-large"));
        assert!(!is_chat_model("moonshot-embedding-v1"));
    }

    #[test]
    fn parses_ids_skipping_malformed_and_non_chat_rows() {
        let json = serde_json::json!({
            "data": [
                { "id": "kimi-k2-0905-preview", "object": "model" },
                { "id": "" },
                { "object": "model" },
                { "id": "text-embedding-3-large", "object": "model" },
                { "id": "moonshot-v1-128k", "object": "model" },
            ]
        });
        let ids: Vec<String> = parse_live_models(&json).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["kimi-k2-0905-preview", "moonshot-v1-128k"]);
    }

    #[test]
    fn missing_or_malformed_data_yields_empty() {
        assert!(parse_live_models(&serde_json::json!({})).is_empty());
        assert!(parse_live_models(&serde_json::json!({ "data": "nope" })).is_empty());
    }

    // Prevents: the table here going over what Moonshot says about a model.
    #[test]
    fn what_a_row_says_wins_and_a_new_model_needs_no_table() {
        let row = |id: &str| {
            serde_json::json!({ "id": id, "context_length": 1_048_576,
                "supports_image_in": true, "supports_reasoning": true })
        };
        let json = serde_json::json!({ "data": [row("kimi-k2.7-code"), row("novel-1")] });
        let models = parse_live_models(&json);
        assert_eq!(models.len(), 2);
        for model in models {
            assert_eq!(model.context_window, 1_048_576);
            assert_eq!(model.supports_vision, Some(true));
            assert_ne!(model.supports_thinking, Some(true));
        }
    }
}
