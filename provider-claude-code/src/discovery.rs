//! Live model discovery: `GET /v1/models` (with the subscription OAuth bearer)
//! is the source of truth for the catalog slice — ids, display names,
//! context/output limits, and the capability tree all come from the API. Ids
//! are namespaced `claude-code/<id>` and carry no pricing (subscription
//! billing). When the endpoint refuses the OAuth token (403) the curated
//! fallback slice is reconciled instead of blanking a working provider. A 401
//! (the token itself was turned down) or an expired token is `auth_expired`,
//! and the last known slice stays.
//!
//! Discovery has no turn: while an account source holds the accounts, it
//! uses the global account's token (`accounts::credential` with no account),
//! and a 401 asks the source once more.
use crate::accounts::{self, AccountError, AccountSource, AccountToken, Credential};
use crate::config::{DEFAULT_API_URL, extract_access_token};
use crate::errors::{SIGN_IN_EXPIRED, SIGN_IN_REJECTED, auth_expired, upstream_unavailable};
use crate::request::{ANTHROPIC_VERSION, OAUTH_BETA, auth_header};
use crate::{PROVIDER_ID, auth, curated, router_client, state};
use futures::future::BoxFuture;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use llm_router::types::events::ErrorKind;
use llm_router::types::model::Model;
use llm_router::types::router::{RefreshModelsRequest, RefreshModelsResponse};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// Periodic catalog refresh cadence. Anthropic's catalog moves slowly, so a
/// coarse interval is plenty; boot and router::on-ready refreshes cover the rest.
const MODELS_REFRESH_INTERVAL: Duration = Duration::from_secs(15 * 60);

/// Derive the models endpoint from the configured messages endpoint
/// (`…/v1/messages` → `…/v1/models`). The page size covers Anthropic's
/// full model list in one request.
pub fn models_url(api_url: &str) -> String {
    let base = match api_url.strip_suffix("/messages") {
        Some(base) => base.to_string(),
        None => "https://api.anthropic.com/v1".to_string(),
    };
    format!("{base}/models?limit=1000")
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

/// One live row → catalog Model, namespaced `claude-code/<id>`. Tolerant of
/// missing fields: an API that stops sending limits or capabilities degrades to
/// conservative defaults, never to a parse failure. No pricing (subscription).
///
/// Generation filter: this provider only implements adaptive thinking, so a
/// model the API marks as thinking-capable but NOT adaptive-capable (the
/// pre-4.6 generation) would 400 the moment a thinking_level arrives — those
/// rows are excluded. Exception: the haiku family (cheap tier, no adaptive
/// release yet) stays with thinking gated off.
fn model_from_live(row: &Value) -> Option<Model> {
    let id = row
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let thinking = cap_supported(row, &["thinking"]);
    let adaptive = cap_supported(row, &["thinking", "types", "adaptive"]);
    let legacy_thinking_only = thinking == Some(true) && adaptive == Some(false);
    if legacy_thinking_only && !curated::base_id(id).starts_with("claude-haiku-") {
        return None; // legacy-thinking-only generation
    }
    Some(Model {
        id: format!("claude-code/{id}"),
        provider: PROVIDER_ID.into(),
        display_name: row
            .get("display_name")
            .and_then(Value::as_str)
            .map(|n| format!("{n} (Claude Code)")),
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
        // The provider has no response_format implementation, regardless of
        // what the model itself supports.
        supports_structured_output: Some(false),
        thinking_budgets: None,
        // Subscription billing: no per-token pricing.
        pricing: None,
        speeds: curated::speed_tiers(id),
        inputs: None,
        speech: None,
    })
}

pub fn parse_live_models(json: &Value) -> Vec<Model> {
    json.get("data")
        .and_then(Value::as_array)
        .map(|rows| rows.iter().filter_map(model_from_live).collect())
        .unwrap_or_default()
}

enum FetchOutcome {
    Ok(Vec<Model>),
    /// 403: this endpoint refuses the token; streaming is gated separately.
    AuthFailed,
    /// 401: Anthropic turned the token down.
    Rejected,
    Transient(String),
}

async fn fetch_live_models(
    http: &reqwest::Client,
    url: &str,
    credential_value: &str,
) -> FetchOutcome {
    let (auth_name, auth_value) = auth_header(credential_value);
    let req = http
        .get(url)
        .header(auth_name, auth_value)
        .header("anthropic-version", ANTHROPIC_VERSION)
        .header("anthropic-beta", OAUTH_BETA);
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => return FetchOutcome::Transient(format!("models fetch failed: {e}")),
    };
    let status = resp.status().as_u16();
    if status == 401 {
        return FetchOutcome::Rejected;
    }
    if status == 403 {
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

/// One fetch; with an account source's token, one more after a 401 with the
/// token the source gives when asked again (D140). A token refused twice is
/// dropped from the source's cache; a source that gives none when asked
/// again is its error (`busy` keeps the slice, not a sign-in to redo).
async fn fetch_models(
    http: &reqwest::Client,
    url: &str,
    access_token: &str,
    account: Option<&AccountToken>,
    accounts: &dyn AccountSource,
) -> Result<FetchOutcome, AccountError> {
    let outcome = fetch_live_models(http, url, access_token).await;
    if matches!(outcome, FetchOutcome::Rejected)
        && let Some(refused) = account
        && let Some(fresh) = accounts::ask_again(accounts, refused).await?
    {
        let second = fetch_live_models(http, url, &fresh.access_token).await;
        if matches!(second, FetchOutcome::Rejected) {
            accounts.invalidate(&fresh.account);
        }
        return Ok(second);
    }
    Ok(outcome)
}

/// An account with no token to give: a sign-in to redo is `auth_expired`
/// (setup asks for it); anything else keeps the last known slice.
fn account_failure(error: AccountError) -> Error {
    match error.kind() {
        ErrorKind::AuthExpired => auth_expired(error.message()),
        _ => upstream_unavailable(error.message()),
    }
}

/// The refresh flow; returns the reconciled slice size. The credential comes
/// from the account source (the global account), or without one from the
/// vault / dev fallback (not the router config, unlike an API-key provider),
/// so discovery and streaming share one OAuth source.
pub async fn refresh_models(
    iii: &IIIClient,
    http: &reqwest::Client,
    accounts: &dyn AccountSource,
) -> Result<usize, Error> {
    let token = state::load_token(iii).await;
    let api_url = match router_client::resolve(iii, token.as_deref()).await {
        Ok(r) => r.api_url.unwrap_or_else(|| DEFAULT_API_URL.to_string()),
        Err(_) => DEFAULT_API_URL.to_string(),
    };

    let credential = accounts::credential(accounts, None, || auth::fetch_fresh_credential(iii))
        .await
        .map_err(account_failure)?;
    let (access_token, account): (String, Option<AccountToken>) = match credential {
        Credential::Account(account) => (account.access_token.clone(), Some(account)),
        Credential::Legacy(credential) => {
            // No usable OAuth credential → genuinely unconfigured: prune the
            // slice so the picker reflects that instead of showing rows that
            // can't be called.
            let Some(access_token) = credential.as_ref().and_then(extract_access_token) else {
                eprintln!(
                    "[provider-claude-code] no Claude Code login found (vault, \
                     ~/.claude/.credentials.json, macOS Keychain); listing no models"
                );
                router_client::reconcile(iii, vec![], token.as_deref()).await?;
                return Ok(0);
            };
            if credential.as_ref().is_some_and(auth::expired) {
                return Err(auth_expired(SIGN_IN_EXPIRED));
            }
            (access_token, None)
        }
    };

    let url = models_url(&api_url);
    let outcome = fetch_models(http, &url, &access_token, account.as_ref(), accounts)
        .await
        .map_err(account_failure)?;
    let rejected = match &account {
        Some(account) => accounts::rejected_message(&account.account),
        None => SIGN_IN_REJECTED.to_string(),
    };
    match outcome {
        FetchOutcome::Ok(models) if !models.is_empty() => {
            let count = models.len();
            router_client::reconcile(iii, models, token.as_deref()).await?;
            Ok(count)
        }
        // Live endpoint accepted the token but returned nothing usable, or
        // refused the OAuth bearer for this endpoint: the token is still good
        // for streaming (that path is separately gated), so reconcile the
        // curated fallback rather than blanking a working provider.
        FetchOutcome::Ok(_) | FetchOutcome::AuthFailed => {
            let models = curated::curated_models();
            let count = models.len();
            router_client::reconcile(iii, models, token.as_deref()).await?;
            Ok(count)
        }
        FetchOutcome::Rejected => Err(auth_expired(rejected)),
        // Blip: keep the previous slice (spec § reconcile-to-empty guidance).
        FetchOutcome::Transient(msg) => Err(upstream_unavailable(msg)),
    }
}

pub fn make_refresh_models(
    iii: IIIClient,
    http: reqwest::Client,
    accounts: Arc<dyn AccountSource>,
) -> impl Fn(RefreshModelsRequest) -> BoxFuture<'static, Result<RefreshModelsResponse, Error>>
+ Send
+ Sync
+ 'static {
    move |_req: RefreshModelsRequest| {
        let (iii, http, accounts) = (iii.clone(), http.clone(), accounts.clone());
        Box::pin(async move {
            let count = refresh_models(&iii, &http, accounts.as_ref()).await?;
            Ok(RefreshModelsResponse { ok: true, count })
        })
    }
}

/// Periodic catalog reconcile while the worker runs. A transient failure keeps
/// the last known slice; the next tick retries.
pub async fn refresh_models_periodically(
    iii: IIIClient,
    http: reqwest::Client,
    accounts: Arc<dyn AccountSource>,
) {
    let mut ticker = tokio::time::interval(MODELS_REFRESH_INTERVAL);
    ticker.tick().await; // consume the immediate first tick (boot already refreshed)
    loop {
        ticker.tick().await;
        match refresh_models(&iii, &http, accounts.as_ref()).await {
            Ok(count) => {
                println!("[provider-claude-code] periodic catalog refresh: {count} models")
            }
            Err(e) => eprintln!(
                "[provider-claude-code] periodic catalog refresh failed ({e}); keeping last known catalog"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// One-shot `/v1/models` stub answering `status` with an empty body.
    async fn models_stub(status: &'static str) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 8192];
                let _ = sock.read(&mut buf).await;
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}"
                );
                let _ = sock.write_all(response.as_bytes()).await;
            }
        });
        format!("http://{addr}/v1/models")
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_401_rejects_the_sign_in_while_a_403_only_refuses_the_endpoint() {
        let http = reqwest::Client::new();
        let url = models_stub("401 Unauthorized").await;
        assert!(matches!(
            fetch_live_models(&http, &url, "oauth-token").await,
            FetchOutcome::Rejected
        ));
        let url = models_stub("403 Forbidden").await;
        assert!(matches!(
            fetch_live_models(&http, &url, "oauth-token").await,
            FetchOutcome::AuthFailed
        ));
    }

    /// `/v1/models` stub for many requests: a one-model list for `Bearer
    /// <good>`, 401 otherwise; records each request's bearer.
    async fn bearer_models_stub(
        good: &'static str,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let record = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                let bearer = head
                    .lines()
                    .find_map(|line| line.strip_prefix("authorization: bearer "))
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let (status, body) = if bearer == good {
                    ("200 OK", r#"{"data":[{"id":"claude-opus-4-8"}]}"#)
                } else {
                    ("401 Unauthorized", "{}")
                };
                record.lock().unwrap().push(bearer);
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(response.as_bytes()).await;
            }
        });
        (format!("http://{addr}/v1/models"), seen)
    }

    /// tmux with the global account `work`; its n-th token is `work-<n>`.
    fn tmux_accounts() -> crate::accounts::TmuxAccounts<crate::accounts::testing::FakeEngine> {
        use crate::accounts::testing::{FakeEngine, in_one_hour};
        let asked = std::sync::atomic::AtomicUsize::new(0);
        crate::accounts::TmuxAccounts::new(FakeEngine::new(move |function_id, payload| {
            match function_id {
                crate::accounts::CREDENTIAL_FN => {
                    let n = asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    Ok(serde_json::json!({
                        "account": payload["account"],
                        "access_token": format!("work-{n}"),
                        "expires_at_ms": in_one_hour()
                    }))
                }
                other => panic!("unexpected call {other}"),
            }
        }))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_401_on_an_account_token_asks_the_source_once_more() {
        let accounts = tmux_accounts();
        let token = accounts.token("work").await.unwrap();
        let (url, seen) = bearer_models_stub("work-2").await;
        let outcome = fetch_models(
            &reqwest::Client::new(),
            &url,
            &token.access_token,
            Some(&token),
            &accounts,
        )
        .await;
        assert!(matches!(&outcome, Ok(FetchOutcome::Ok(models)) if models.len() == 1));
        assert_eq!(*seen.lock().unwrap(), ["work-1", "work-2"]);

        // A second 401 stays a rejection; the vault path never asks again.
        let (url, seen) = bearer_models_stub("never").await;
        let token = accounts.token("work").await.unwrap();
        assert!(matches!(
            fetch_models(
                &reqwest::Client::new(),
                &url,
                &token.access_token,
                Some(&token),
                &accounts
            )
            .await,
            Ok(FetchOutcome::Rejected)
        ));
        assert_eq!(seen.lock().unwrap().len(), 2);
        // The token refused twice is asked for again, not served from the cache.
        assert_eq!(accounts.token("work").await.unwrap().access_token, "work-4");
        let (url, seen) = bearer_models_stub("never").await;
        assert!(matches!(
            fetch_models(
                &reqwest::Client::new(),
                &url,
                "vault-token",
                None,
                &accounts
            )
            .await,
            Ok(FetchOutcome::Rejected)
        ));
        assert_eq!(*seen.lock().unwrap(), ["vault-token"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_busy_source_on_the_second_ask_keeps_the_slice_instead_of_asking_for_a_sign_in() {
        use crate::accounts::testing::{FakeEngine, in_one_hour, tmux_error};
        let asked = std::sync::atomic::AtomicUsize::new(0);
        let accounts = crate::accounts::TmuxAccounts::new(FakeEngine::new(move |_, _| match asked
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        {
            0 => Ok(serde_json::json!({
                "account": "work", "access_token": "work-1", "expires_at_ms": in_one_hour()
            })),
            _ => Err(tmux_error("busy")),
        }));
        let token = accounts.token("work").await.unwrap();
        let (url, seen) = bearer_models_stub("never").await;
        let outcome = fetch_models(
            &reqwest::Client::new(),
            &url,
            &token.access_token,
            Some(&token),
            &accounts,
        )
        .await;
        let Err(error) = outcome else {
            panic!("want the source's error")
        };
        assert_eq!(error, AccountError::Busy("work".into()));
        assert_eq!(*seen.lock().unwrap(), ["work-1"], "no second request");
        match account_failure(error) {
            Error::Remote { code, .. } => assert_eq!(code, "provider/upstream_unavailable"),
            other => panic!("want Remote, got {other:?}"),
        }
    }

    #[test]
    fn an_account_to_sign_in_again_is_auth_expired_and_the_rest_keep_the_slice() {
        let code = |e: Error| match e {
            Error::Remote { code, .. } => code,
            other => panic!("want Remote, got {other:?}"),
        };
        assert_eq!(
            code(account_failure(AccountError::NotSignedIn("work".into()))),
            "provider/auth_expired"
        );
        assert_eq!(
            code(account_failure(AccountError::TokenExpired("work".into()))),
            "provider/auth_expired"
        );
        assert_eq!(
            code(account_failure(AccountError::Busy("work".into()))),
            "provider/upstream_unavailable"
        );
        assert_eq!(
            code(account_failure(AccountError::Unavailable("gone".into()))),
            "provider/upstream_unavailable"
        );
    }

    #[test]
    fn models_url_derives_from_messages_endpoint() {
        assert_eq!(
            models_url("https://api.anthropic.com/v1/messages"),
            "https://api.anthropic.com/v1/models?limit=1000"
        );
        assert_eq!(
            models_url("http://127.0.0.1:9999/v1/messages"),
            "http://127.0.0.1:9999/v1/models?limit=1000"
        );
        // unrecognized shape falls back to the public endpoint
        assert_eq!(
            models_url("https://proxy.example/custom"),
            "https://api.anthropic.com/v1/models?limit=1000"
        );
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
        assert_eq!(
            ids,
            [
                "claude-code/claude-haiku-4-5-20251001",
                "claude-code/claude-image-x"
            ]
        );
        assert_eq!(models[0].supports_thinking, Some(false));
        assert_eq!(models[1].supports_thinking, Some(false));
        assert!(models[0].pricing.is_none());
    }

    #[test]
    fn parses_capabilities_limits_and_namespaces_id() {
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
        assert_eq!(m.id, "claude-code/claude-opus-4-8");
        assert_eq!(m.provider, "claude-code");
        assert_eq!(
            m.display_name.as_deref(),
            Some("Claude Opus 4.8 (Claude Code)")
        );
        assert_eq!(m.context_window, 1_000_000);
        assert_eq!(m.max_output_tokens, 128_000);
        assert_eq!(m.supports_thinking, Some(true));
        assert_eq!(m.supports_xhigh, Some(true));
        assert_eq!(m.supports_vision, Some(true));
        // provider-local truth, not the model's: no response_format support
        assert_eq!(m.supports_structured_output, Some(false));
        // subscription: no pricing enrichment
        assert!(m.pricing.is_none());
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
        assert_eq!(m.id, "claude-code/claude-mystery-9");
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
