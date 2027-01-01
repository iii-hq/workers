//! Live model discovery: `GET /models` on the Copilot API endpoint is the
//! source of truth for the catalog slice — ids AND metadata, since the
//! listing is capability-structured (see [`crate::catalog`]). Admission
//! keeps the slice harness-usable: chat models with tool support that the
//! subscription actually enables. Everything admitted is reconciled through
//! the router's single write path.
use crate::auth;
use crate::catalog::model_from_row;
use crate::errors::upstream_unavailable;
use crate::exchange::{BearerCache, DEFAULT_TOKEN_URL, ExchangeError, fresh_bearer};
use crate::request::client_headers;
use crate::{router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::types::model::Model;
use llm_router::types::router::RefreshModelsResponse;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

/// Derive the models endpoint from the chat completions endpoint
/// (`…/chat/completions` → `…/models`).
///
/// A configured endpoint that does not end in `/chat/completions` still
/// resolves against its own origin: an operator routing Copilot through a
/// gateway must not have the listing request — and the bearer on it — sent
/// to the public host instead.
pub fn models_url(api_url: &str) -> String {
    if let Some(base) = api_url.strip_suffix("/chat/completions") {
        return format!("{base}/models");
    }
    match reqwest::Url::parse(api_url) {
        Ok(mut url) => {
            url.set_path("/models");
            url.set_query(None);
            url.to_string()
        }
        Err(_) => "https://api.githubcopilot.com/models".to_string(),
    }
}

/// Harness-usable models only. Four gates, each removing rows that would be
/// dead or wrong in the picker:
///
/// - chat type with `tool_calls` — the agent loop needs both.
/// - `policy.state != "disabled"` — the real per-account gate. A disabled
///   policy means the model has not been approved for this account and a
///   call fails with "model not supported"; absent policy means none needed.
///   (`model_picker_enabled` is deliberately NOT used: it reflects an
///   editor-side picker preference and reads `false` for every row on
///   accounts that have never toggled models in an editor.)
/// - `supported_endpoints` must include `/chat/completions` when the row
///   declares them — some models are Messages-API only.
/// - preview rows with no `model_picker_category` are the editor's internal
///   feature models (search, compaction, exec agents), not chat models.
pub fn admit(row: &Value) -> bool {
    let chat = row
        .pointer("/capabilities/type")
        .and_then(Value::as_str)
        .map(|t| t == "chat")
        .unwrap_or(false);
    let tools = row
        .pointer("/capabilities/supports/tool_calls")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let policy_allows = row
        .pointer("/policy/state")
        .and_then(Value::as_str)
        .map(|s| s != "disabled")
        .unwrap_or(true);
    let chat_endpoint = match row.get("supported_endpoints").and_then(Value::as_array) {
        Some(eps) if !eps.is_empty() => eps
            .iter()
            .filter_map(Value::as_str)
            .any(|e| e == "/chat/completions"),
        _ => true,
    };
    let internal_preview = row.get("preview").and_then(Value::as_bool).unwrap_or(false)
        && row
            .get("model_picker_category")
            .and_then(Value::as_str)
            .is_none();
    chat && tools && policy_allows && chat_endpoint && !internal_preview
}

/// Probe concurrency: small enough to look like a client checking its model
/// list, large enough that a refresh stays quick.
const PROBE_CONCURRENCY: usize = 4;

/// Ask the upstream whether this account may actually call `model`.
///
/// Entitlement is per-plan and NOT exposed anywhere in the listing (two
/// models from the same vendor with identical `policy`, `capabilities`, and
/// picker category differ: one answers, the other returns
/// `model_not_supported`). A one-token request is the only authoritative
/// check. Refusals are rejected before generation, so they consume no quota,
/// and successes cost a single token on models the plan already includes.
async fn probe_model(http: &reqwest::Client, api_url: &str, bearer: &str, model: &str) -> bool {
    let mut req = http
        .post(api_url)
        .header("authorization", format!("Bearer {bearer}"))
        .header("content-type", "application/json")
        .header("x-initiator", "agent");
    for (name, value) in client_headers() {
        req = req.header(name, value);
    }
    let body = serde_json::json!({
        "model": model,
        "max_tokens": 1,
        "messages": [{ "role": "user", "content": "hi" }],
    });
    let Ok(resp) = req.json(&body).send().await else {
        // Network trouble is not evidence of unavailability — keep the model
        // and let the real call surface (and self-heal) any refusal.
        return true;
    };
    if resp.status().is_success() {
        return true;
    }
    let text = resp.text().await.unwrap_or_default();
    !crate::errors::is_model_not_supported(&text)
}

/// Keep only the models this account can actually call. Preserves listing
/// order so the picker stays stable.
///
/// Verdicts persist (`state::ProbeResults`), so a model is probed once and
/// then answered from cache until the TTL lapses. That matters for cost: a
/// successful probe on a premium model spends a premium request, not just a
/// token, and a refresh runs at boot, on every `router::on-ready` event, and
/// after each sign-in. A `timed` one, which nobody asked for, only probes models
/// it has never seen.
async fn retain_callable(
    iii: &IIIClient,
    http: &reqwest::Client,
    api_url: &str,
    bearer: &str,
    models: Vec<Model>,
    timed: bool,
) -> Result<Vec<Model>, Error> {
    let mut results = match state::load_probe_results(iii).await {
        // Without them every model would look new.
        Err(error) if timed => return Err(error),
        Ok(results) if timed || !results.expired() => results,
        _ => state::ProbeResults::default(),
    };
    if results.taken_at == 0 {
        results.taken_at = crate::now_ms() / 1000;
    }
    let unknown: Vec<String> = models
        .iter()
        .map(|m| crate::catalog::upstream_id(&m.id).to_string())
        .filter(|id| !results.verdicts.contains_key(id))
        .collect();
    if !unknown.is_empty() {
        println!(
            "[provider-github-copilot] probing {} model(s) not yet classified",
            unknown.len()
        );
    }
    for chunk in unknown.chunks(PROBE_CONCURRENCY) {
        let checks = chunk
            .iter()
            .map(|id| async move { probe_model(http, api_url, bearer, id).await });
        for (id, ok) in chunk.iter().zip(futures::future::join_all(checks).await) {
            results.verdicts.insert(id.clone(), ok);
        }
    }
    if !unknown.is_empty() {
        state::store_probe_results(iii, &results).await;
    }
    let callable = models
        .into_iter()
        .filter(|m| {
            results
                .verdicts
                .get(crate::catalog::upstream_id(&m.id))
                .copied()
                .unwrap_or(true)
        })
        .collect();
    Ok(callable)
}

pub fn parse_live_models(json: &Value) -> Vec<Model> {
    json.get("data")
        .and_then(Value::as_array)
        .map(|rows| {
            dedupe_snapshots(
                rows.iter()
                    .filter(|row| admit(row))
                    .filter_map(model_from_row)
                    .filter(|m| m.input_limit.is_none_or(|limit| limit >= MIN_PROMPT_TOKENS))
                    .collect(),
            )
        })
        .unwrap_or_default()
}

/// A model whose prompt limit is under this cannot hold a harness turn (the
/// system prompt, tools and history): gpt-4o-mini and gpt-3.5-turbo list
/// 12,288. A row that lists no limit is kept.
const MIN_PROMPT_TOKENS: u64 = 32_000;

/// The `2024-11-20`, `0613` or `preview` an upstream id ends with, when it
/// names a snapshot of a model rather than the model itself.
fn snapshot_suffix(id: &str) -> Option<&str> {
    let dated = |tail: &str, shape: &str| {
        tail.len() == shape.len()
            && tail.bytes().zip(shape.bytes()).all(|(c, s)| {
                if s == b'd' {
                    c.is_ascii_digit()
                } else {
                    c == s
                }
            })
    };
    if id.ends_with("-preview") {
        return Some("preview");
    }
    [("-dddd-dd-dd"), ("-dddd")].into_iter().find_map(|shape| {
        let start = id.len().checked_sub(shape.len())?;
        let tail = id.get(start..)?;
        dated(tail, shape).then(|| &tail[1..])
    })
}

/// Copilot lists a model beside its dated snapshots, all under one name, so
/// a picker shows the same name several times. A snapshot whose name a
/// plain id also carries is dropped (it stays callable by id); twins left
/// over are told apart by their suffix: "GPT-4o (2024-11-20)".
fn dedupe_snapshots(models: Vec<Model>) -> Vec<Model> {
    use std::collections::{HashMap, HashSet};
    let name = |m: &Model| {
        m.display_name
            .clone()
            .unwrap_or_else(|| crate::catalog::upstream_id(&m.id).to_string())
    };
    let suffix = |m: &Model| snapshot_suffix(crate::catalog::upstream_id(&m.id)).map(String::from);
    let plain: HashSet<String> = models
        .iter()
        .filter(|m| suffix(m).is_none())
        .map(name)
        .collect();
    let kept: Vec<Model> = models
        .into_iter()
        .filter(|m| suffix(m).is_none() || !plain.contains(&name(m)))
        .collect();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for m in &kept {
        *counts.entry(name(m)).or_default() += 1;
    }
    kept.into_iter()
        .map(|mut m| {
            let n = name(&m);
            if counts[&n] > 1
                && let Some(sfx) = suffix(&m)
            {
                m.display_name = Some(format!("{n} ({sfx})"));
            }
            m
        })
        .collect()
}

enum FetchOutcome {
    Ok(Vec<Model>),
    AuthFailed,
    Transient(String),
}

async fn fetch_live_models(http: &reqwest::Client, url: &str, bearer: &str) -> FetchOutcome {
    let mut req = http
        .get(url)
        .header("authorization", format!("Bearer {bearer}"));
    for (name, value) in client_headers() {
        req = req.header(name, value);
    }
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

/// The refresh flow; returns the reconciled slice size. `timed`: the router asks
/// again by itself.
pub async fn refresh_models(
    iii: &IIIClient,
    http: &reqwest::Client,
    cache: &BearerCache,
    timed: bool,
) -> Result<usize, Error> {
    let token = state::load_token(iii).await;
    let resolved = router_client::resolve(iii, token.as_deref()).await?;

    let Some(credential) = auth::resolve_credential(iii).await else {
        // Never signed in anywhere this worker can see: prune the slice so
        // the picker reflects reality instead of stale rows.
        router_client::reconcile_exclusive(iii, vec![], token.as_deref()).await?;
        return Ok(0);
    };
    let bearer = match fresh_bearer(http, cache, &credential, DEFAULT_TOKEN_URL).await {
        Ok(b) => b,
        Err(ExchangeError::Unauthorized(_)) => {
            // Revoked login / no Copilot access: the models are unusable.
            cache.invalidate();
            router_client::reconcile_exclusive(iii, vec![], token.as_deref()).await?;
            return Ok(0);
        }
        Err(ExchangeError::Transient(msg)) => return Err(upstream_unavailable(msg)),
    };

    // Operator api_url override wins over the exchange endpoint (same
    // precedence the stream path uses).
    let api_url = resolved
        .api_url
        .clone()
        .or_else(|| bearer.api_url.clone())
        .unwrap_or_else(|| crate::exchange::DEFAULT_API_URL.to_string());
    match fetch_live_models(http, &models_url(&api_url), &bearer.token).await {
        FetchOutcome::Ok(models) => {
            let listed = models.len();
            // The listing advertises models this plan cannot call; verify
            // rather than guess, so the picker only ever offers what works.
            let models = retain_callable(iii, http, &api_url, &bearer.token, models, timed).await?;
            let count = models.len();
            if count < listed {
                println!(
                    "[provider-github-copilot] {} of {listed} listed models are available on this plan",
                    count
                );
            }
            router_client::reconcile_exclusive(iii, models, token.as_deref()).await?;
            Ok(count)
        }
        FetchOutcome::AuthFailed => {
            // The bearer that produced the 401/403 is dead: drop it so the
            // next call re-exchanges instead of reusing it until the margin.
            cache.invalidate();
            router_client::reconcile_exclusive(iii, vec![], token.as_deref()).await?;
            Ok(0)
        }
        // Blip: keep the previous slice (spec § reconcile-to-empty guidance).
        FetchOutcome::Transient(msg) => Err(upstream_unavailable(msg)),
    }
}

/// Input of `provider::github-copilot::refresh_models`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct RefreshModelsRequest {
    /// The router asks by itself, as it does every so often: verdicts older than
    /// a day stay, since a probe can cost a premium request.
    #[serde(default)]
    pub timed: bool,
}

pub fn make_refresh_models(
    iii: IIIClient,
    http: reqwest::Client,
    cache: BearerCache,
) -> impl Fn(RefreshModelsRequest) -> BoxFuture<'static, Result<RefreshModelsResponse, Error>>
+ Send
+ Sync
+ 'static {
    move |req: RefreshModelsRequest| {
        let (iii, http, cache) = (iii.clone(), http.clone(), cache.clone());
        Box::pin(async move {
            let count = refresh_models(&iii, &http, &cache, req.timed).await?;
            Ok(RefreshModelsResponse { ok: true, count })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(id: &str, model_type: &str, tools: bool) -> Value {
        json!({
            "id": id,
            "capabilities": {
                "type": model_type,
                "supports": { "tool_calls": tools }
            },
            // every row on an account that never toggled models in an editor
            // reads false here; admission must not gate on it
            "model_picker_enabled": false
        })
    }

    #[test]
    fn models_url_derives_from_completions_endpoint() {
        assert_eq!(
            models_url("https://api.githubcopilot.com/chat/completions"),
            "https://api.githubcopilot.com/models"
        );
        assert_eq!(
            models_url("http://127.0.0.1:9999/v1/chat/completions"),
            "http://127.0.0.1:9999/v1/models"
        );
    }

    #[test]
    fn models_url_keeps_a_custom_origin_instead_of_the_public_host() {
        // an operator's gateway must not have the listing — and the bearer
        // on it — redirected to GitHub
        assert_eq!(
            models_url("https://gateway.internal/custom"),
            "https://gateway.internal/models"
        );
        // only an unparseable endpoint falls back
        assert_eq!(
            models_url("not a url"),
            "https://api.githubcopilot.com/models"
        );
    }

    #[test]
    fn admission_requires_chat_and_tools() {
        assert!(admit(&row("gpt-5.2", "chat", true)));
        // embeddings and other non-chat types are dead in the agent loop
        assert!(!admit(&row("text-embedding-3-small", "embeddings", false)));
        // no tool support → dead in the agent loop
        assert!(!admit(&row("chatty", "chat", false)));
        // missing capabilities tree → not admitted
        assert!(!admit(&json!({ "id": "bare" })));
    }

    #[test]
    fn admission_honors_the_account_policy_gate() {
        let mut disabled = row("claude-x", "chat", true);
        disabled["policy"] = json!({ "state": "disabled" });
        assert!(!admit(&disabled), "policy-disabled model would 404");

        let mut enabled = row("claude-y", "chat", true);
        enabled["policy"] = json!({ "state": "enabled" });
        assert!(admit(&enabled));

        // absent policy = none required
        assert!(admit(&row("gpt-4o", "chat", true)));
    }

    #[test]
    fn admission_requires_a_chat_completions_endpoint_when_declared() {
        let mut messages_only = row("claude-z", "chat", true);
        messages_only["supported_endpoints"] = json!(["/v1/messages"]);
        assert!(!admit(&messages_only));

        let mut both = row("claude-w", "chat", true);
        both["supported_endpoints"] = json!(["/v1/messages", "/chat/completions"]);
        assert!(admit(&both));

        // absent or empty list: no constraint declared
        let mut empty = row("gpt-4o", "chat", true);
        empty["supported_endpoints"] = json!([]);
        assert!(admit(&empty));
    }

    #[test]
    fn admission_drops_the_editors_internal_preview_models() {
        // preview + no picker category = an editor feature model (search,
        // compaction, exec agents), not a chat model
        let mut internal = row("copilot-search-a", "chat", true);
        internal["preview"] = json!(true);
        assert!(!admit(&internal));

        // a real preview model the picker categorizes stays
        let mut public_preview = row("gemini-3.1-pro-preview", "chat", true);
        public_preview["preview"] = json!(true);
        public_preview["model_picker_category"] = json!("versatile");
        assert!(admit(&public_preview));
    }

    #[test]
    fn parses_rows_applying_admission_and_prefix() {
        let listing = json!({ "data": [
            row("gpt-5.2", "chat", true),
            row("claude-sonnet-4.6", "chat", true),
            row("text-embedding-3-small", "embeddings", false),
            { "id": "", "capabilities": { "type": "chat",
              "supports": { "tool_calls": true } } },
        ]});
        let ids: Vec<String> = parse_live_models(&listing)
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, ["copilot/gpt-5.2", "copilot/claude-sonnet-4.6"]);
    }

    fn named(id: &str, name: &str) -> Value {
        let mut r = row(id, "chat", true);
        r["name"] = json!(name);
        r
    }

    #[test]
    fn snapshots_of_a_listed_alias_are_hidden_and_other_twins_are_dated() {
        let listing = json!({ "data": [
            named("gpt-4o-mini-2024-07-18", "GPT-4o mini"),
            named("gpt-4o-2024-11-20", "GPT-4o"),
            named("gpt-4o-2024-08-06", "GPT-4o"),
            named("gpt-4.1-2025-04-14", "GPT-4.1"),
            named("gpt-3.5-turbo-0613", "GPT 3.5 Turbo"),
            named("gpt-4-o-preview", "GPT-4o"),
            named("gpt-4.1", "GPT-4.1"),
            named("gpt-4o-mini", "GPT-4o mini"),
            named("gpt-4o", "GPT-4o"),
            // no plain id in this group: both stay, told apart by date
            named("o9-2026-01-02", "o9"),
            named("o9-2026-03-04", "o9"),
        ]});
        let rows: Vec<(String, Option<String>)> = parse_live_models(&listing)
            .into_iter()
            .map(|m| (m.id, m.display_name))
            .collect();
        let expect = |id: &str, name: &str| (id.to_string(), Some(name.to_string()));
        assert_eq!(
            rows,
            [
                expect("copilot/gpt-3.5-turbo-0613", "GPT 3.5 Turbo"),
                expect("copilot/gpt-4.1", "GPT-4.1"),
                expect("copilot/gpt-4o-mini", "GPT-4o mini"),
                expect("copilot/gpt-4o", "GPT-4o"),
                expect("copilot/o9-2026-01-02", "o9 (2026-01-02)"),
                expect("copilot/o9-2026-03-04", "o9 (2026-03-04)"),
            ]
        );
    }

    #[test]
    fn models_with_a_small_prompt_limit_are_dropped() {
        let sized = |id: &str, prompt: u64| {
            let mut r = row(id, "chat", true);
            r["capabilities"]["limits"] = json!({ "max_prompt_tokens": prompt });
            r
        };
        let listing = json!({ "data": [
            sized("gpt-4o-mini", 12_288),
            sized("gpt-3.5-turbo-0613", 12_288),
            sized("gpt-4o", 64_000),
            sized("gpt-4.1", 128_000),
            // no limit listed: kept, nothing says it is small
            row("gpt-5.2", "chat", true),
        ]});
        let ids: Vec<String> = parse_live_models(&listing)
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(
            ids,
            ["copilot/gpt-4o", "copilot/gpt-4.1", "copilot/gpt-5.2"]
        );
    }

    #[test]
    fn missing_or_malformed_data_yields_empty() {
        assert!(parse_live_models(&json!({})).is_empty());
        assert!(parse_live_models(&json!({ "data": "nope" })).is_empty());
    }
}
