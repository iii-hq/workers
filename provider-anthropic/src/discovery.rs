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
use llm_router::types::model::{Model, ReasoningEffort};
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

/// The efforts a live row reports, least first: every level under
/// `capabilities.effort` marked supported, by the API's own names, so a level
/// it adds later needs no release. `None` when the row does not say (the
/// router's model file may), empty when it says there are none. A row that only
/// rules levels out leaves the three every model with efforts has, less those:
/// filled from the file, a level it ruled out would be offered again. (`xhigh`
/// alone is no such case, `supports_xhigh` carries it.)
fn reported_efforts(row: &Value) -> Option<Vec<ReasoningEffort>> {
    let effort = row.pointer("/capabilities/effort")?.as_object()?;
    if effort.get("supported").and_then(Value::as_bool) == Some(false) {
        return Some(Vec::new());
    }
    let mut levels: Vec<&String> = effort
        .iter()
        .filter(|(_, level)| level.get("supported").and_then(Value::as_bool) == Some(true))
        .map(|(name, _)| name)
        .collect();
    let rules_out = |level: &Value| level.get("supported").and_then(Value::as_bool) == Some(false);
    let common = ["low", "medium", "high"].map(String::from);
    if levels.is_empty() {
        let mut others = effort
            .iter()
            .filter(|(name, _)| !["xhigh", "minimal"].contains(&name.as_str()));
        if !others.any(|(_, level)| rules_out(level)) {
            return None;
        }
        levels.extend(
            common
                .iter()
                .filter(|name| !effort.get(*name).is_some_and(rules_out)),
        );
    }
    levels.sort_by_key(|name| crate::thinking::effort_rank(name));
    Some(
        levels
            .into_iter()
            .map(|name| ReasoningEffort {
                effort: name.clone(),
                description: None,
                default: false,
            })
            .collect(),
    )
}

/// Whether the row takes the `thinking` value this worker would send to turn
/// thinking off on it; `None` when it does not say.
fn reported_off(row: &Value, id: &str) -> Option<bool> {
    let switch = crate::thinking::off_switch(id).mode;
    cap_supported(row, &["thinking", "types", switch])
}

/// A row's model id: a non-empty string, or the row is not a model.
fn row_id(row: &Value) -> Option<&str> {
    row.get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// One live row → catalog Model. Tolerant of missing fields: an API that
/// stops sending limits or capabilities degrades to the same conservative
/// defaults the old unknown-model path used, never to a parse failure.
///
/// This provider only asks for adaptive thinking, so a model that thinks
/// another way (Opus 4.5, Sonnet 4.5 and older take a token budget) is listed
/// as one that does not think. It still answers, and takes an effort if its
/// row or the router's model file has any.
fn model_from_live(row: &Value) -> Option<Model> {
    let id = row_id(row)?;
    let thinking = cap_supported(row, &["thinking"]);
    let adaptive = cap_supported(row, &["thinking", "types", "adaptive"]);
    // Adaptive support is the operative flag for this provider; plain
    // thinking-supported only matters when it is an explicit `false`.
    let supports_thinking = if thinking == Some(false) {
        Some(false)
    } else {
        adaptive.or(thinking)
    };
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
        supports_thinking,
        supports_xhigh: cap_supported(row, &["effort", "xhigh"]),
        supports_thinking_off: if supports_thinking == Some(false) {
            None
        } else {
            reported_off(row, id)
        },
        reasoning_efforts: reported_efforts(row),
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
    fn models_without_adaptive_thinking_stay_with_thinking_off() {
        let yes = serde_json::json!({ "supported": true });
        let budget_only = serde_json::json!({
            "supported": true, "types": { "adaptive": { "supported": false }, "disabled": yes }
        });
        let json = serde_json::json!({
            "data": [
                { "id": "claude-opus-4-5-20251101", "capabilities": {
                    "thinking": budget_only,
                    "effort": { "supported": true, "low": yes, "medium": yes, "high": yes }
                } },
                { "id": "claude-sonnet-4-5-20250929", "capabilities": {
                    "thinking": budget_only, "effort": { "supported": false }
                } },
                { "id": "claude-haiku-4-5-20251001", "capabilities": { "thinking": budget_only } },
                { "id": "claude-image-x", "capabilities": { "thinking": { "supported": false } } },
            ]
        });
        let models = parse_live_models(&json);
        let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "claude-opus-4-5-20251101",
                "claude-sonnet-4-5-20250929",
                "claude-haiku-4-5-20251001",
                "claude-image-x"
            ]
        );
        assert!(models.iter().all(|m| m.supports_thinking == Some(false)));
        // Nothing to turn off: this provider never turns it on.
        assert!(models.iter().all(|m| m.supports_thinking_off.is_none()));
        let counts: Vec<Option<usize>> = models
            .iter()
            .map(|m| m.reasoning_efforts.as_ref().map(Vec::len))
            .collect();
        assert_eq!(counts, [Some(3), Some(0), None, None]);
        assert_eq!(models[2].pricing.as_ref().unwrap().input, Some(1.0));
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
            }]
        });
        let models = parse_live_models(&json);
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
    fn efforts_and_the_off_switch_come_from_the_row() {
        let yes = serde_json::json!({ "supported": true });
        let no = serde_json::json!({ "supported": false });
        let row = |id: &str, effort: Value, types: Value| {
            serde_json::json!({ "data": [{ "id": id, "capabilities": {
                "effort": effort, "thinking": { "supported": true, "types": types }
            } }] })
        };
        let read = |json: Value| parse_live_models(&json).remove(0);
        let names = |m: &Model| -> Option<Vec<String>> {
            let efforts = m.reasoning_efforts.as_ref()?;
            Some(efforts.iter().map(|e| e.effort.clone()).collect())
        };

        // All levels, least first, one this worker has never heard of included.
        let m = read(row(
            "claude-sonnet-5-5",
            serde_json::json!({ "supported": true, "max": yes, "low": yes, "xhigh": no,
                "high": yes, "medium": yes, "zenith": yes }),
            serde_json::json!({ "adaptive": yes, "disabled": no, "between_tools": yes }),
        ));
        assert_eq!(
            names(&m).unwrap(),
            ["low", "medium", "high", "max", "zenith"]
        );
        assert_eq!(m.supports_thinking_off, Some(true));

        // `between_tools` is not what this worker sends here, so it is no switch.
        let m = read(row(
            "claude-x",
            serde_json::json!({ "supported": false, "low": no }),
            serde_json::json!({ "adaptive": yes, "disabled": no, "between_tools": yes }),
        ));
        assert_eq!(names(&m), Some(vec![]));
        assert_eq!(m.supports_thinking_off, Some(false));

        // Only some ruled out: the common ones stay, and `max` does not come back.
        let left = |names: &[&str]| Some(names.iter().map(|n| n.to_string()).collect());
        for (denied, want) in [
            (&["max"][..], left(&["low", "medium", "high"])),
            (&["max", "low"], left(&["medium", "high"])),
            (&["low", "medium", "high"], left(&[])),
            (&["xhigh"], None),
            (&["minimal"], None),
        ] {
            let mut effort = serde_json::json!({ "supported": true });
            for name in denied {
                effort[*name] = no.clone();
            }
            let m = read(row("claude-opus-5-6", effort, serde_json::json!({})));
            assert_eq!(names(&m), want, "{denied:?}");
        }

        // A row that does not say leaves both open, for the router's model file.
        let m = read(serde_json::json!({ "data": [{ "id": "claude-opus-5-6" }] }));
        assert_eq!(names(&m), None);
        assert_eq!(m.supports_thinking_off, None);
    }

    /// As a gateway may send them: every level, `xhigh` refused or left null, and
    /// nothing known. The picker shows exactly what the row says.
    #[test]
    fn a_row_without_xhigh_does_not_offer_it() {
        let yes = serde_json::json!({ "supported": true });
        let no = serde_json::json!({ "supported": false });
        let thinking = serde_json::json!({ "supported": true, "types": { "adaptive": yes } });
        let row = |id: &str, xhigh: &Value| {
            serde_json::json!({ "id": id, "capabilities": { "thinking": thinking, "effort": {
                "supported": true, "low": yes, "medium": yes, "high": yes, "xhigh": xhigh, "max": yes
            } } })
        };
        let models = parse_live_models(&serde_json::json!({ "data": [
            row("claude-opus-5-6", &yes),
            row("claude-sonnet-4-6", &no),
            row("claude-opus-4-6", &Value::Null),
            { "id": "claude-opus-4-5-20251101" },
        ] }));
        let efforts: Vec<Option<Vec<&str>>> = models
            .iter()
            .map(|m| {
                let efforts = m.reasoning_efforts.as_ref()?;
                Some(efforts.iter().map(|e| e.effort.as_str()).collect())
            })
            .collect();
        assert_eq!(
            efforts,
            [
                Some(vec!["low", "medium", "high", "xhigh", "max"]),
                Some(vec!["low", "medium", "high", "max"]),
                Some(vec!["low", "medium", "high", "max"]),
                None,
            ]
        );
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
