//! Live model discovery: `GET /v1/models` is the source of truth for the
//! catalog slice — ids, display names, context/output limits, and the
//! capability tree all come from the API. Only pricing is filled locally
//! (curated::pricing_for); the slice reconciles through the router's single
//! write path.
use crate::config::{AuthMode, DEFAULT_API_URL, credential_parts};
use crate::curated::pricing_for;
use crate::errors::upstream_unavailable;
use crate::request::{ANTHROPIC_VERSION, auth_header};
use crate::{PROVIDER_ID, router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::provider_scaffold::endpoint_count::sibling_url;
use llm_router::types::model::Model;
use llm_router::types::router::{RefreshModelsRequest, RefreshModelsResponse};
use serde_json::Value;

/// Derive the models endpoint from the configured messages endpoint
/// (`…/v1/messages` → `…/v1/models`). The page size covers Anthropic's
/// full model list in one request.
/// `None` for any other shape: guessing a host would send the operator's key
/// somewhere they did not configure.
pub fn models_url(api_url: &str) -> Option<String> {
    sibling_url(api_url, &["/messages"], "models").map(|url| format!("{url}?limit=1000"))
}

/// `capabilities.<path...>.supported` from a live row; absent stays None so
/// downstream gating remains permissive-but-honest.
fn cap_supported(row: &Value, path: &[&str]) -> Option<bool> {
    let mut node = row.get("capabilities")?;
    for key in path {
        node = node.get(key)?;
    }
    node.get("supported").and_then(Value::as_bool)
}

/// One live row → catalog Model. Tolerant of missing fields: an API that
/// stops sending limits or capabilities degrades to the same conservative
/// defaults the old unknown-model path used, never to a parse failure.
///
/// Generation filter: this provider only implements adaptive thinking, so a
/// model the API marks as thinking-capable but NOT adaptive-capable (the
/// pre-4.6 generation: Sonnet 4.5, Opus 4.5 and older) would 400 the moment
/// a thinking_level arrives — those rows are excluded from the slice
/// entirely. Exception: Haiku 4.5, the legacy-only cheap tier, stays with
/// thinking gated off (a thinking_level on it degrades with a warning
/// instead of erroring); Haiku 5.5 reports adaptive, so it thinks.
/// Rows with no capability data stay (permissive for future shapes); rows
/// that cannot think at all stay with thinking gated off.
/// A row's model id: a non-empty string, or the row is not a model.
fn row_id(row: &Value) -> Option<&str> {
    row.get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn model_from_live(row: &Value) -> Option<Model> {
    let id = row_id(row)?;
    let thinking = cap_supported(row, &["thinking"]);
    let adaptive = cap_supported(row, &["thinking", "types", "adaptive"]);
    let legacy_thinking_only = thinking == Some(true) && adaptive == Some(false);
    if legacy_thinking_only && !crate::curated::base_id(id).starts_with("claude-haiku-") {
        return None; // legacy-thinking-only generation
    }
    Some(Model {
        id: id.to_string(),
        provider: PROVIDER_ID.into(),
        display_name: row
            .get("display_name")
            .and_then(Value::as_str)
            .map(String::from),
        context_window: row
            .get("max_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(200_000),
        max_output_tokens: row
            .get("max_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(8192),
        input_limit: None,
        // Adaptive support is the operative flag for this provider; plain
        // thinking-supported only matters when it is an explicit `false`.
        supports_thinking: if thinking == Some(false) {
            Some(false)
        } else {
            adaptive.or(thinking)
        },
        supports_xhigh: cap_supported(row, &["effort", "xhigh"]),
        supports_thinking_off: if thinking == Some(false) {
            None
        } else {
            crate::thinking::supports_off(id)
        },
        reasoning_efforts: None,
        supports_tools: Some(true), // uniform across the Messages API
        supports_vision: cap_supported(row, &["image_input"]),
        supports_cache: Some(true),
        // response_format goes out as `output_config.format` (wire::format),
        // so the model's own structured-outputs support is the provider's.
        supports_structured_output: cap_supported(row, &["structured_outputs"]),
        thinking_budgets: None,
        pricing: pricing_for(id),
        speeds: crate::curated::speed_tiers(id),
        inputs: None,
        speech: None,
    })
}

fn owner(row: &Value) -> Option<&str> {
    row.get("owned_by")
        .and_then(Value::as_str)
        .filter(|o| !o.is_empty())
}

fn owned_by_anthropic(owner: &str) -> bool {
    owner
        .get(..9)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("anthropic"))
}

/// Vendor filter: a gateway serving the Messages API for several vendors
/// (CLIProxyAPI, for one) may list all of them here, rewriting the other
/// vendors' ids to look like Claude's while each row keeps its real
/// `owned_by`. When the list mixes vendors (some row is owned by
/// Anthropic), rows owned by anyone else are not this provider's. A list
/// where no row says Anthropic is kept whole: api.anthropic.com sends no
/// `owned_by`, and some gateways put their own name there on every row.
/// Only a row with a model id counts towards that: a malformed row is
/// ignored, as if it were absent.
pub fn parse_live_models(json: &Value) -> Vec<Model> {
    let Some(rows) = json.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mixed = rows
        .iter()
        .filter(|row| row_id(row).is_some())
        .filter_map(owner)
        .any(owned_by_anthropic);
    rows.iter()
        .filter(|row| !mixed || owner(row).is_none_or(owned_by_anthropic))
        .filter_map(model_from_live)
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
    auth_mode: AuthMode,
) -> FetchOutcome {
    let (auth_name, auth_value) = auth_header(auth_mode, credential_value);
    let req = http
        .get(url)
        .header(auth_name, auth_value)
        .header("anthropic-version", ANTHROPIC_VERSION);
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
    let (credential_value, auth_mode) = credential_parts(&credential);

    let api_url = resolved
        .api_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_API_URL);
    let Some(url) = models_url(api_url) else {
        return Err(upstream_unavailable(
            "no models endpoint for the configured api_url: it must end in /messages",
        ));
    };
    match fetch_live_models(http, &url, credential_value, auth_mode).await {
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
    fn models_url_derives_from_messages_endpoint() {
        assert_eq!(
            models_url("https://api.anthropic.com/v1/messages"),
            Some("https://api.anthropic.com/v1/models?limit=1000".into())
        );
        assert_eq!(
            models_url("http://127.0.0.1:9999/v1/messages"),
            Some("http://127.0.0.1:9999/v1/models?limit=1000".into())
        );
        assert_eq!(
            models_url("https://proxy.example/v1/messages/"),
            Some("https://proxy.example/v1/models?limit=1000".into())
        );
        assert_eq!(
            models_url("https://proxy.example/v1/messages?beta=true"),
            Some("https://proxy.example/v1/models?limit=1000".into())
        );
        // Never another host: the request carries the operator's key.
        for api_url in [
            "https://proxy.example/custom",
            "https://proxy.example/custom#/messages",
            "https://proxy.example/v1",
            "https://messages",
            "",
        ] {
            assert_eq!(models_url(api_url), None, "{api_url}");
        }
    }

    #[test]
    fn a_mixed_vendor_list_keeps_only_anthropic_rows() {
        // As a multi-vendor gateway lists them: its own Claude rows, and
        // another vendor's model under a rewritten claude-* id.
        let json = serde_json::json!({
            "data": [
                { "id": "claude-haiku-5-5", "owned_by": "anthropic" },
                { "id": "claude-fable-5-dd-ini-tpg", "owned_by": "openai" },
                { "id": "claude-mystery-9" },
                { "id": "claude-sonnet-5-5", "owned_by": "Anthropic" },
                { "id": "claude-vertex-x", "owned_by": "anthropic-vertex" },
                { "id": "claude-blank-owner", "owned_by": "" },
                { "id": "claude-null-owner", "owned_by": null }
            ]
        });
        let ids: Vec<String> = parse_live_models(&json).into_iter().map(|m| m.id).collect();
        assert_eq!(
            ids,
            [
                "claude-haiku-5-5",
                "claude-mystery-9",
                "claude-sonnet-5-5",
                "claude-vertex-x",
                "claude-blank-owner",
                "claude-null-owner"
            ]
        );
    }

    #[test]
    fn a_list_with_no_anthropic_owner_is_kept_whole() {
        // A gateway that names itself (or "openai") as the owner of every row.
        let json = serde_json::json!({
            "data": [
                { "id": "claude-haiku-5-5", "owned_by": "openai" },
                { "id": "claude-sonnet-5-5", "owned_by": "library" }
            ]
        });
        let ids: Vec<String> = parse_live_models(&json).into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["claude-haiku-5-5", "claude-sonnet-5-5"]);
    }

    #[test]
    fn a_row_without_an_id_does_not_turn_the_vendor_filter_on() {
        // The Anthropic-owned row is no model (no id, or an empty or
        // non-string one): the list is read as if it were absent.
        for malformed in [
            serde_json::json!({ "owned_by": "anthropic" }),
            serde_json::json!({ "id": "", "owned_by": "anthropic" }),
            serde_json::json!({ "id": 7, "owned_by": "anthropic" }),
        ] {
            let json = serde_json::json!({
                "data": [malformed, { "id": "claude-sonnet", "owned_by": "gateway" }]
            });
            let ids: Vec<String> = parse_live_models(&json).into_iter().map(|m| m.id).collect();
            assert_eq!(ids, ["claude-sonnet"]);
        }
    }

    #[test]
    fn legacy_thinking_only_rows_are_filtered_except_haiku() {
        let legacy_caps = serde_json::json!({
            "thinking": { "supported": true, "types": { "adaptive": { "supported": false } } }
        });
        let json = serde_json::json!({
            "data": [
                { "id": "claude-opus-4-1-20250805", "capabilities": legacy_caps },
                { "id": "claude-haiku-4-5-20251001", "capabilities": legacy_caps },
                {
                    "id": "claude-image-x",
                    "capabilities": { "thinking": { "supported": false } }
                },
            ]
        });
        let models = parse_live_models(&json);
        // non-adaptive thinker dropped; the haiku family (cheap tier, no
        // adaptive release yet) and a can't-think-at-all model both stay
        // with thinking gated off
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["claude-haiku-4-5-20251001", "claude-image-x"]);
        assert_eq!(models[0].supports_thinking, Some(false));
        assert_eq!(models[1].supports_thinking, Some(false));
        assert_eq!(models[0].pricing.as_ref().unwrap().input, Some(1.0));
    }

    #[test]
    fn parses_capabilities_limits_and_pricing() {
        let json = serde_json::json!({
            "data": [{
                "id": "claude-opus-4-8",
                "display_name": "Claude Opus 4.8",
                "max_input_tokens": 1_000_000,
                "max_tokens": 128_000,
                "capabilities": {
                    "image_input": { "supported": true },
                    "thinking": {
                        "supported": true,
                        "types": { "adaptive": { "supported": true } }
                    },
                    "effort": {
                        "supported": true,
                        "xhigh": { "supported": true }
                    },
                    "structured_outputs": { "supported": true }
                }
            },
            {
                "id": "claude-sonnet-4-5-20250929",
                "capabilities": {
                    "thinking": {
                        "supported": true,
                        "types": { "adaptive": { "supported": false } }
                    }
                }
            }]
        });
        let models = parse_live_models(&json);
        // the legacy (non-adaptive) sonnet 4.5 row is filtered out
        assert_eq!(models.len(), 1);
        let m = &models[0];
        assert_eq!(m.id, "claude-opus-4-8");
        assert_eq!(m.provider, "anthropic");
        assert_eq!(m.display_name.as_deref(), Some("Claude Opus 4.8"));
        assert_eq!(m.context_window, 1_000_000);
        assert_eq!(m.max_output_tokens, 128_000);
        assert_eq!(m.supports_thinking, Some(true));
        assert_eq!(m.supports_xhigh, Some(true));
        assert_eq!(m.supports_vision, Some(true));
        assert_eq!(m.supports_structured_output, Some(true));
        assert_eq!(m.pricing.as_ref().unwrap().input, Some(5.0));
    }

    #[test]
    fn structured_output_follows_the_live_capability() {
        let json = serde_json::json!({
            "data": [
                { "id": "claude-a", "capabilities": { "structured_outputs": { "supported": true } } },
                { "id": "claude-b", "capabilities": { "structured_outputs": { "supported": false } } },
                { "id": "claude-c", "capabilities": {} },
            ]
        });
        let flags: Vec<Option<bool>> = parse_live_models(&json)
            .iter()
            .map(|m| m.supports_structured_output)
            .collect();
        // absent stays unknown, which the router's gate treats as unsupported
        assert_eq!(flags, [Some(true), Some(false), None]);
    }

    #[test]
    fn missing_capabilities_degrade_to_conservative_defaults() {
        let json = serde_json::json!({
            "data": [
                { "id": "claude-mystery-9", "display_name": "Mystery" },
                { "id": "" },
                { "display_name": "no id" },
            ]
        });
        let models = parse_live_models(&json);
        assert_eq!(models.len(), 1);
        let m = &models[0];
        assert_eq!(m.context_window, 200_000);
        assert_eq!(m.max_output_tokens, 8192);
        assert_eq!(m.supports_thinking, None);
        assert_eq!(m.supports_xhigh, None);
        assert!(m.pricing.is_none());
    }

    #[test]
    fn missing_or_malformed_data_yields_empty() {
        assert!(parse_live_models(&serde_json::json!({})).is_empty());
        assert!(parse_live_models(&serde_json::json!({ "data": "nope" })).is_empty());
    }
}
