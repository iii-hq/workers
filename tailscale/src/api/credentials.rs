//! The access token the admin API is called with.
//!
//! In order:
//!
//! 1. `auth::get_token { provider }` (`api.auth_provider`, default `tailscale`),
//!    for deployments whose credential vault holds the OAuth client and hands
//!    out short-lived tokens. The answer is `{ access_token, expires_at? }`
//!    (Unix seconds) or `{ api_key }`, optionally wrapped in `{ credential }`.
//!    No function serving it, or a `null` answer, moves on.
//! 2. An OAuth client: `api.oauth_client_id` with `api.oauth_client_secret`
//!    as `secret://NAME` or `env://NAME`, resolved through `secrets::resolve`
//!    and exchanged at `/api/v2/oauth/token` (client credentials).
//! 3. An API access token: `api.api_key` as `secret://NAME` or `env://NAME`.
//!
//! The token is kept in memory only, until a minute before it expires, until
//! the settings change, or until the API refuses it. It is never logged and
//! never returned.

use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::time::Instant;

use super::EngineCall;
use super::secrets;
use crate::config::ApiConfig;

const GET_TOKEN_FN: &str = "auth::get_token";
/// Renew this long before a token's stated expiry.
const EARLY: Duration = Duration::from_secs(60);
/// Without a stated expiry, ask again after this long.
const DEFAULT_LIFETIME: Duration = Duration::from_secs(300);

struct Cached {
    token: String,
    until: Instant,
    /// Which settings produced it; a change drops it.
    settings: [u8; 32],
}

pub struct Tokens {
    engine: EngineCall,
    cached: Mutex<Option<Cached>>,
    http: reqwest::Client,
}

impl Tokens {
    pub fn new(engine: EngineCall) -> Self {
        Self {
            engine,
            cached: Mutex::new(None),
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("reqwest client builds"),
        }
    }

    /// Drop the cached token, after the API refused it.
    pub fn forget(&self) {
        *self.cached.lock().unwrap() = None;
    }

    pub async fn token(&self, settings: &ApiConfig) -> Result<String, String> {
        let fingerprint = fingerprint(settings);
        if let Some(cached) = self.cached.lock().unwrap().as_ref()
            && cached.settings == fingerprint
            && Instant::now() < cached.until
        {
            return Ok(cached.token.clone());
        }
        let (token, lifetime) = self.fetch(settings).await?;
        // A token with less than a minute left is used for this call and not kept.
        let until = Instant::now() + lifetime.saturating_sub(EARLY);
        *self.cached.lock().unwrap() = Some(Cached {
            token: token.clone(),
            until,
            settings: fingerprint,
        });
        Ok(token)
    }

    pub(super) async fn fetch(&self, settings: &ApiConfig) -> Result<(String, Duration), String> {
        let hook_note = if settings.auth_provider.trim().is_empty() {
            "api.auth_provider is empty".to_string()
        } else if !self.hook_available().await {
            "no worker serves auth::get_token".to_string()
        } else {
            let provider = settings.auth_provider.trim().to_string();
            match (self.engine)(GET_TOKEN_FN.to_string(), json!({ "provider": provider })).await {
                Ok(answer) => match parse_hook_answer(&answer) {
                    Some((_, lifetime)) if lifetime.is_zero() => {
                        format!("auth::get_token answered an expired token for `{provider}`")
                    }
                    Some(found) => return Ok(found),
                    None if answer.is_null() => {
                        format!("auth::get_token has no credential for `{provider}`")
                    }
                    None => format!(
                        "auth::get_token answered `{provider}` without an access_token or api_key"
                    ),
                },
                Err(error) if is_missing_function(&error) => {
                    "no worker serves auth::get_token".to_string()
                }
                Err(error) => format!("auth::get_token failed: {error}"),
            }
        };
        if !settings.oauth_client_id.trim().is_empty() && !settings.oauth_client_secret.is_empty() {
            let secret = secrets::resolve(&self.engine, &settings.oauth_client_secret).await?;
            return self.client_credentials(settings, &secret).await;
        }
        if !settings.api_key.is_empty() {
            let key = secrets::resolve(&self.engine, &settings.api_key).await?;
            return Ok((key, DEFAULT_LIFETIME));
        }
        Err(format!(
            "no_credentials: the admin API needs a credential: {}; or set api.oauth_client_id \
             with api.oauth_client_secret (secret://NAME), or api.api_key (secret://NAME)",
            hook_note
        ))
    }

    /// Whether a worker serves `auth::get_token`, so the engine does not log an
    /// expected `function_not_found` on every token fetch of a deployment without one.
    async fn hook_available(&self) -> bool {
        match (self.engine)(
            "engine::functions::list".to_string(),
            json!({ "prefix": "auth::" }),
        )
        .await
        {
            Ok(listed) => lists_function(&listed, GET_TOKEN_FN, &super::own_namespace()),
            // Cannot tell: ask the hook itself, and read its answer.
            Err(_) => true,
        }
    }

    async fn client_credentials(
        &self,
        settings: &ApiConfig,
        secret: &str,
    ) -> Result<(String, Duration), String> {
        let url = super::endpoint(&settings.base_url, "/oauth/token", &[])?;
        let mut form = vec![
            ("grant_type", "client_credentials".to_string()),
            ("client_id", settings.oauth_client_id.trim().to_string()),
            ("client_secret", secret.to_string()),
        ];
        if !settings.oauth_scopes.trim().is_empty() {
            form.push(("scope", settings.oauth_scopes.trim().to_string()));
        }
        let response = self
            .http
            .post(url)
            .form(&form)
            .timeout(Duration::from_millis(settings.timeout_ms))
            .send()
            .await
            .map_err(|error| {
                format!(
                    "unavailable: the OAuth token endpoint did not answer: {}",
                    error.without_url()
                )
            })?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let detail = body
                .get("message")
                .or_else(|| body.get("error"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let detail = secrets::scrub(&detail.replace(secret, secrets::WITHHELD));
            return Err(format!(
                "unauthorized: the OAuth client `{}` was refused ({status}){}",
                settings.oauth_client_id.trim(),
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            ));
        }
        let token = body
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .ok_or("unauthorized: the OAuth token endpoint answered without an access_token")?;
        let lifetime = body
            .get("expires_in")
            .and_then(Value::as_u64)
            .map(Duration::from_secs)
            .unwrap_or(DEFAULT_LIFETIME);
        Ok((token.to_string(), lifetime))
    }
}

/// `{access_token, expires_at?}` or `{api_key}` (also `key`, `password`), optionally under `credential`.
fn parse_hook_answer(answer: &Value) -> Option<(String, Duration)> {
    let credential = answer.get("credential").unwrap_or(answer);
    let text = |field: &str| {
        credential
            .get(field)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
    };
    if let Some(token) = text("access_token") {
        let lifetime = credential
            .get("expires_at")
            .and_then(Value::as_u64)
            .map(|at| {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                Duration::from_secs(at.saturating_sub(now))
            })
            .unwrap_or(DEFAULT_LIFETIME);
        return Some((token, lifetime));
    }
    ["api_key", "key", "password"]
        .into_iter()
        .find_map(text)
        .map(|key| (key, DEFAULT_LIFETIME))
}

/// Whether `namespace` has `function_id`. `engine::functions::list` answers every namespace, and
/// a call reaches only one: [`own_namespace`](super::own_namespace) for this worker's.
pub(crate) fn lists_function(listed: &Value, function_id: &str, namespace: &str) -> bool {
    let items = match listed {
        Value::Array(items) => items.as_slice(),
        Value::Object(map) => map
            .get("functions")
            .or_else(|| map.get("items"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default(),
        _ => &[],
    };
    items.iter().any(|item| {
        let of = item.get("namespace").and_then(Value::as_str);
        item.get("function_id")
            .or_else(|| item.get("id"))
            .or_else(|| item.get("name"))
            .and_then(Value::as_str)
            == Some(function_id)
            && of.is_none_or(|of| of == namespace)
    })
}

fn is_missing_function(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("function_not_found") || lower.contains("function not found")
}

fn fingerprint(settings: &ApiConfig) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in [
        &settings.base_url,
        &settings.auth_provider,
        &settings.oauth_client_id,
        &settings.oauth_client_secret,
        &settings.oauth_scopes,
        &settings.api_key,
    ] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    hash.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_function_of_the_asked_namespace_is_listed() {
        let of = |namespace: &str| {
            json!({ "functions": [
                { "function_id": "state::get", "namespace": "default" },
                { "function_id": "state::entries", "namespace": namespace },
            ] })
        };
        let entries = |listed: &Value, ours: &str| lists_function(listed, "state::entries", ours);
        for ours in ["default", "orders-1234abcd"] {
            assert!(entries(&of(ours), ours), "{ours}");
        }
        assert!(!entries(&of("orders-1234abcd"), "default"));
        assert!(!entries(&of("default"), "orders-1234abcd"));
        // An engine that names no namespace has only one.
        let unnamed = json!([{ "function_id": "state::entries" }]);
        assert!(entries(&unnamed, "default"));
    }

    #[test]
    fn hook_answers_in_both_shapes() {
        let (token, _) = parse_hook_answer(&json!({"access_token": "t1"})).unwrap();
        assert_eq!(token, "t1");
        let (token, _) =
            parse_hook_answer(&json!({"credential": {"type": "api_key", "api_key": "k1"}}))
                .unwrap();
        assert_eq!(token, "k1");
        assert!(parse_hook_answer(&json!({"type": "oauth"})).is_none());
        assert!(parse_hook_answer(&Value::Null).is_none());
    }

    #[test]
    fn an_expired_hook_token_gets_no_lifetime() {
        let (_, lifetime) =
            parse_hook_answer(&json!({"access_token": "t", "expires_at": 1})).unwrap();
        assert_eq!(lifetime, Duration::ZERO);
    }
}
