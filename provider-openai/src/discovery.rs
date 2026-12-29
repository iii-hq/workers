//! Live model discovery: `GET /v1/models` is the source of truth for the
//! catalog's id list — filtered to current-generation chat/reasoning
//! families, deduplicated against dated snapshots, enriched with the local
//! metadata table (OpenAI's API carries no capability data), and reconciled
//! through the router's single write path.
use crate::config::DEFAULT_API_URL;
use crate::curated::{base_id, enrich, is_legacy_generation};
use crate::errors::upstream_unavailable;
use crate::{router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::provider_scaffold::endpoint_count::sibling_url;
use llm_router::types::model::Model;
use llm_router::types::router::{RefreshModelsRequest, RefreshModelsResponse};
use serde_json::Value;
use std::collections::HashSet;

/// Derive the models endpoint from either supported generation endpoint.
/// `None` for any other shape: guessing a host would send the operator's key
/// somewhere they did not configure.
pub fn models_url(api_url: &str) -> Option<String> {
    sibling_url(api_url, &["/chat/completions", "/responses"], "models")
}

/// Substrings marking a non-chat modality (embeddings, audio, image, …).
/// Applied to OpenAI's catalog AND custom OpenAI-compatible endpoints, since
/// a local server may also expose embedding models on /v1/models.
const NON_CHAT: [&str; 15] = [
    "embed",
    "whisper",
    "tts",
    "audio",
    "dall-e",
    "image",
    "moderation",
    "realtime",
    "gpt-live",
    "transcribe",
    "search",
    "babbage",
    "davinci",
    "ada",
    "curie",
];

/// True when the (lowercased) id is not an obvious non-chat modality.
fn is_chat_modality(lower: &str) -> bool {
    !NON_CHAT.iter().any(|term| lower.contains(term))
}

pub fn is_chat_model(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    let chat_family = lower.starts_with("gpt-")
        || lower.starts_with("chatgpt")
        || (lower.len() >= 2 && lower.starts_with('o') && lower.as_bytes()[1].is_ascii_digit());
    chat_family && is_chat_modality(&lower)
}

pub fn parse_live_models(json: &Value) -> Vec<Model> {
    let raw_ids: Vec<String> = json
        .get("data")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|raw| {
                    raw.get("id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default();

    let filtered: Vec<String> = raw_ids
        .iter()
        .filter(|id| is_chat_model(id) && !is_legacy_generation(id))
        .cloned()
        .collect();

    // Custom OpenAI-compatible servers (LMStudio, Ollama, vLLM) serve
    // arbitrarily-named models that the gpt-/o-series family gate and the
    // legacy denylist would discard entirely. When OpenAI-style filtering
    // admits nothing but the server did return models, it is plainly not
    // OpenAI: list everything it serves, only dropping non-chat modalities.
    // Real OpenAI always carries a current family, so this never triggers
    // against api.openai.com.
    let ids = if filtered.is_empty() && !raw_ids.is_empty() {
        raw_ids
            .into_iter()
            .filter(|id| is_chat_modality(&id.to_ascii_lowercase()))
            .collect()
    } else {
        filtered
    };

    // Dated snapshots are pinning artifacts: when the undated alias is also
    // live (gpt-5.1 next to gpt-5.1-2025-11-13), keep only the alias so the
    // picker carries one row per model.
    let live: HashSet<&str> = ids.iter().map(String::as_str).collect();
    ids.iter()
        .filter(|id| {
            let base = base_id(id);
            base == id.as_str() || !live.contains(base)
        })
        .map(|id| enrich(id))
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
    let (resolved, relay_urls) = router_client::resolve_with_relays(iii, token.as_deref()).await?;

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
            "no models endpoint for the configured api_url: it must end in /responses or /chat/completions",
        ));
    };
    match fetch_live_models(http, &url, credential_value).await {
        FetchOutcome::Ok(mut models) => {
            // Fast mode is an api.openai.com feature; a compatible gateway
            // may reject `service_tier`, so its rows advertise no tiers. The
            // documented inputs are api.openai.com's as well, and those of an
            // address that passes requests on to it.
            let official = crate::request::is_official_endpoint(api_url);
            let documented = official || crate::audio::is_taken_at(api_url, &relay_urls);
            for model in &mut models {
                if !official {
                    model.speeds = None;
                }
                if !documented {
                    model.inputs = None;
                }
            }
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
    fn models_url_derives_from_generation_endpoint() {
        assert_eq!(
            models_url("https://api.openai.com/v1/chat/completions"),
            Some("https://api.openai.com/v1/models".into())
        );
        assert_eq!(
            models_url("http://127.0.0.1:9999/v1/chat/completions"),
            Some("http://127.0.0.1:9999/v1/models".into())
        );
        assert_eq!(
            models_url("https://api.openai.com/v1/responses"),
            Some("https://api.openai.com/v1/models".into())
        );
        assert_eq!(
            models_url("http://127.0.0.1:9999/v1/responses/"),
            Some("http://127.0.0.1:9999/v1/models".into())
        );
        assert_eq!(
            models_url("https://proxy.example/v1/responses?beta=true"),
            Some("https://proxy.example/v1/models".into())
        );
        // Never another host: the request carries the operator's key.
        for api_url in [
            "https://proxy.example/custom",
            "https://proxy.example/custom#/responses",
            "https://proxy.example/v1",
            "https://responses",
            "",
        ] {
            assert_eq!(models_url(api_url), None, "{api_url}");
        }
    }

    #[test]
    fn chat_family_filter_admits_gpt_o_series_and_chatgpt_only() {
        assert!(is_chat_model("gpt-5.2"));
        assert!(is_chat_model("gpt-5-mini"));
        assert!(is_chat_model("o3-mini"));
        assert!(is_chat_model("o4-mini"));
        assert!(is_chat_model("chatgpt-4o-latest"));
        assert!(!is_chat_model("text-embedding-3-large"));
        assert!(!is_chat_model("gpt-4o-audio-preview"));
        assert!(!is_chat_model("whisper-1"));
        assert!(!is_chat_model("dall-e-3"));
        assert!(!is_chat_model("gpt-4o-realtime-preview"));
        assert!(!is_chat_model("gpt-live-1.2"));
        assert!(!is_chat_model("gpt-image-1"));
        assert!(!is_chat_model("omni-moderation-latest"));
        assert!(!is_chat_model("davinci-002"));
    }

    #[test]
    fn parses_ids_skipping_malformed_non_chat_and_legacy_rows() {
        let json = serde_json::json!({
            "data": [
                { "id": "gpt-5.1-2025-11-13", "object": "model" },
                { "id": "" },
                { "object": "model" },
                { "id": "text-embedding-3-large", "object": "model" },
                { "id": "o3-mini", "object": "model" },
                { "id": "gpt-4o-mini", "object": "model" },
                { "id": "gpt-3.5-turbo", "object": "model" },
            ]
        });
        let models = parse_live_models(&json);
        // o-series, 4o, and 3.5 are legacy generations; the dated 5.1 stays
        // (its undated alias is not in this list).
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gpt-5.1-2025-11-13");
        assert_eq!(models[0].display_name.as_deref(), Some("GPT-5.1"));
    }

    #[test]
    fn dated_snapshot_drops_when_undated_alias_is_live() {
        let json = serde_json::json!({
            "data": [
                { "id": "gpt-5.1", "object": "model" },
                { "id": "gpt-5.1-2025-11-13", "object": "model" },
                { "id": "gpt-5.4-2026-03-05", "object": "model" },
            ]
        });
        let ids: Vec<String> = parse_live_models(&json).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["gpt-5.1", "gpt-5.4-2026-03-05"]);
    }

    #[test]
    fn custom_compatible_endpoint_lists_all_when_openai_filter_admits_nothing() {
        // An LMStudio/Ollama-style catalog: no id passes the gpt-/o-series
        // family gate, so OpenAI filtering would yield an empty list. The
        // fallback lists everything the server serves, dropping only the
        // embedding model.
        let json = serde_json::json!({
            "data": [
                { "id": "qwen2.5-coder-7b-instruct", "object": "model" },
                { "id": "llama-3.2-3b-instruct", "object": "model" },
                { "id": "nomic-embed-text-v1.5", "object": "model" },
            ]
        });
        let ids: Vec<String> = parse_live_models(&json).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["qwen2.5-coder-7b-instruct", "llama-3.2-3b-instruct"]);
        // Unknown families get conservative defaults, never vanish.
        assert_eq!(parse_live_models(&json)[0].context_window, 128_000);
    }

    #[test]
    fn openai_filter_still_applies_when_some_current_model_is_present() {
        // Mixed catalog with a current OpenAI model present → normal OpenAI
        // filtering (legacy + non-chat dropped), NOT the fallback.
        let json = serde_json::json!({
            "data": [
                { "id": "gpt-5.2", "object": "model" },
                { "id": "o3-mini", "object": "model" },
                { "id": "text-embedding-3-large", "object": "model" },
            ]
        });
        let ids: Vec<String> = parse_live_models(&json).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["gpt-5.2"]);
    }

    #[test]
    fn missing_or_malformed_data_yields_empty() {
        assert!(parse_live_models(&serde_json::json!({})).is_empty());
        assert!(parse_live_models(&serde_json::json!({ "data": "nope" })).is_empty());
    }
}
