//! FCM HTTP v1 (`POST /v1/projects/<id>/messages:send`) with a service
//! account.
//!
//! The access token comes from Google's token endpoint through the JWT bearer
//! grant: an RS256 assertion (`iss` = the account's email, `scope` =
//! `firebase.messaging`, `aud` = the token endpoint, one hour) signed with the
//! account's private key. The token is cached until five minutes before it
//! expires. When FCM answers `401` (other than `THIRD_PARTY_AUTH_ERROR`), the
//! token that failed is dropped and the send is tried once more with a new
//! one; that is the only retry here. FCM refusing the account (a wrong
//! project, a missing role, `SENDER_ID_MISMATCH`, `THIRD_PARTY_AUTH_ERROR`)
//! is the error `SETUP_INVALID`.

use std::sync::{Arc, RwLock};

use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::header::AUTHORIZATION;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;

use crate::clock::SharedClock;
use crate::config::{FcmConfig, project_id, trim_origin};
use crate::error::PushError;
use crate::http::{read_capped, transport_reason};
use crate::outcome::{self, FcmError, Verdict};
use crate::secrets::{SecretCache, SecretValue};
use crate::types::{FcmSendRequest, FcmSendResult, Outcome};

pub const FCM_URL: &str = "https://fcm.googleapis.com";
pub const OAUTH_URL: &str = "https://oauth2.googleapis.com/token";
pub const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:jwt-bearer";
/// The assertion's lifetime; Google accepts at most an hour.
const ASSERTION_LIFETIME_S: u64 = 3_600;
/// A token is replaced this long before Google says it expires.
pub const REFRESH_MARGIN_S: u64 = 300;
/// FCM registration tokens are a few hundred bytes.
const MAX_TOKEN_BYTES: usize = 4_096;
/// Keys of a Message that pick its target; the token is ours to set.
const TARGET_KEYS: [&str; 3] = ["token", "topic", "condition"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FcmSettings {
    pub project_id: Option<String>,
    /// Canonical `secret://` or `env://` reference to the JSON key.
    pub service_account_ref: String,
    pub base_url: String,
    pub oauth_url: String,
}

impl FcmSettings {
    pub fn from_config(config: &FcmConfig) -> Result<Self, String> {
        Ok(Self {
            project_id: config.project_id.clone(),
            service_account_ref: crate::secrets::parse_reference(&config.service_account)?,
            base_url: trim_origin(config.base_url.as_deref().unwrap_or(FCM_URL)),
            oauth_url: config
                .oauth_url
                .clone()
                .unwrap_or_else(|| OAUTH_URL.to_owned()),
        })
    }
}

/// The fields of a Google service account JSON key this worker uses.
#[derive(Deserialize)]
struct ServiceAccountJson {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    private_key_id: Option<String>,
    private_key: String,
    client_email: String,
}

/// A parsed service account. `Debug` leaves the key out.
pub struct ServiceAccount {
    pub client_email: String,
    pub private_key_id: Option<String>,
    pub project_id: Option<String>,
    key: EncodingKey,
}

impl std::fmt::Debug for ServiceAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceAccount")
            .field("client_email", &self.client_email)
            .field("private_key_id", &self.private_key_id)
            .field("project_id", &self.project_id)
            .finish_non_exhaustive()
    }
}

impl ServiceAccount {
    /// Parse the JSON key. Errors never quote the key.
    pub fn parse(json: &str) -> Result<Self, String> {
        let raw: ServiceAccountJson = serde_json::from_str(json)
            .map_err(|_| "is not a service account JSON key".to_string())?;
        // The PEM text is a secret too: wipe it after parsing.
        let pem = SecretValue::new(raw.private_key);
        if raw.kind != "service_account" {
            return Err(format!("has type {:?}, not \"service_account\"", raw.kind));
        }
        if raw.client_email.trim().is_empty() {
            return Err("has no client_email".into());
        }
        let key = EncodingKey::from_rsa_pem(pem.expose().as_bytes())
            .map_err(|_| "has a private_key that is not an RSA PEM key".to_string())?;
        Ok(Self {
            client_email: raw.client_email,
            private_key_id: raw.private_key_id.filter(|id| !id.is_empty()),
            project_id: raw.project_id.filter(|id| !id.is_empty()),
            key,
        })
    }

    /// The RS256 assertion for the JWT bearer grant.
    pub fn assertion(&self, audience: &str, now: u64) -> Result<String, String> {
        #[derive(Serialize)]
        struct Claims<'a> {
            iss: &'a str,
            scope: &'a str,
            aud: &'a str,
            iat: u64,
            exp: u64,
        }
        let mut header = Header::new(Algorithm::RS256);
        header.kid = self.private_key_id.clone();
        let claims = Claims {
            iss: &self.client_email,
            scope: SCOPE,
            aud: audience,
            iat: now,
            exp: now + ASSERTION_LIFETIME_S,
        };
        jsonwebtoken::encode(&header, &claims, &self.key).map_err(|e| e.to_string())
    }
}

struct AccessToken {
    value: String,
    obtained_s: u64,
    expires_s: u64,
}

struct Auth {
    /// SHA-256 of the JSON key the account came from.
    fingerprint: [u8; 32],
    account: ServiceAccount,
    token: Option<AccessToken>,
}

/// A value behind the service account reference that is not a usable key.
struct Refused {
    fingerprint: [u8; 32],
    message: String,
}

#[derive(Default)]
struct Accounts {
    auth: Option<Auth>,
    /// The last value that did not parse, while it is the one served. A
    /// working account, if any, keeps serving meanwhile.
    refused: Option<Refused>,
}

/// Why no access token: the send stops with an error (credentials) or an
/// outcome (Google's endpoint did not answer usefully, try later).
enum TokenFailure {
    Error(PushError),
    Retry(FcmSendResult),
}

impl From<PushError> for TokenFailure {
    fn from(error: PushError) -> Self {
        Self::Error(error)
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct OAuthError {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

pub struct FcmClient {
    settings: FcmSettings,
    /// Swapped when only `request_timeout_ms` changes, so the access token
    /// survives.
    http: RwLock<reqwest::Client>,
    secrets: Arc<SecretCache>,
    clock: SharedClock,
    accounts: Mutex<Accounts>,
}

impl FcmClient {
    pub fn new(
        settings: FcmSettings,
        http: reqwest::Client,
        secrets: Arc<SecretCache>,
        clock: SharedClock,
    ) -> Self {
        Self {
            settings,
            http: RwLock::new(http),
            secrets,
            clock,
            accounts: Mutex::new(Accounts::default()),
        }
    }

    pub fn settings(&self) -> &FcmSettings {
        &self.settings
    }

    /// Use `http` from the next request on; the access token stays.
    pub fn set_http(&self, http: reqwest::Client) {
        *self.http.write().unwrap_or_else(|p| p.into_inner()) = http;
    }

    fn http(&self) -> reqwest::Client {
        self.http.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Age of the access token in use, if any.
    pub async fn token_age_s(&self) -> Option<u64> {
        let accounts = self.accounts.lock().await;
        let token = accounts.auth.as_ref()?.token.as_ref()?;
        Some(self.clock.now_s().saturating_sub(token.obtained_s))
    }

    /// Why the value behind the service account reference is not used, when
    /// it is not.
    pub async fn key_error(&self) -> Option<String> {
        let accounts = self.accounts.lock().await;
        accounts
            .refused
            .as_ref()
            .map(|refused| refused.message.clone())
    }

    /// The access token for the next request, and the project to send to.
    /// The lock is held across a refresh: concurrent sends wait for one
    /// token instead of each asking Google.
    async fn bearer(&self) -> Result<(String, String), TokenFailure> {
        let json = self.secrets.get(&self.settings.service_account_ref).await?;
        let fingerprint = json.fingerprint();
        let mut accounts = self.accounts.lock().await;
        let current = accounts
            .auth
            .as_ref()
            .is_some_and(|auth| auth.fingerprint == fingerprint);
        let known_bad = accounts
            .refused
            .as_ref()
            .is_some_and(|refused| refused.fingerprint == fingerprint);
        if current {
            accounts.refused = None;
        } else if !known_bad {
            match ServiceAccount::parse(json.expose()) {
                Ok(account) => {
                    accounts.auth = Some(Auth {
                        fingerprint,
                        account,
                        token: None,
                    });
                    accounts.refused = None;
                }
                Err(why) => {
                    let message = format!("{} {why}", self.settings.service_account_ref);
                    tracing::error!(
                        service_account = self.settings.service_account_ref,
                        keeping_previous = accounts.auth.is_some(),
                        "{message}"
                    );
                    accounts.refused = Some(Refused {
                        fingerprint,
                        message,
                    });
                }
            }
        }
        let refused = accounts.refused.as_ref().map(|r| r.message.clone());
        let Some(auth) = accounts.auth.as_mut() else {
            return Err(PushError::invalid(refused.unwrap_or_else(|| {
                format!(
                    "{} gave no service account",
                    self.settings.service_account_ref
                )
            }))
            .into());
        };
        let project = self
            .settings
            .project_id
            .clone()
            .or_else(|| auth.account.project_id.clone())
            .ok_or_else(|| {
                PushError::not_configured(
                    "fcm.project_id is not set and the service account names no project_id",
                )
            })?;
        project_id(&project).map_err(|e| PushError::invalid(format!("project id {e}")))?;
        let now = self.clock.now_s();
        if let Some(token) = &auth.token
            && now + REFRESH_MARGIN_S < token.expires_s
        {
            return Ok((token.value.clone(), project));
        }
        auth.token = None;
        let token = self.fetch_token(&auth.account, now).await?;
        let value = token.value.clone();
        auth.token = Some(token);
        Ok((value, project))
    }

    async fn fetch_token(
        &self,
        account: &ServiceAccount,
        now: u64,
    ) -> Result<AccessToken, TokenFailure> {
        let assertion = account
            .assertion(&self.settings.oauth_url, now)
            .map_err(|_| {
                PushError::invalid(format!(
                    "{} could not sign an RS256 assertion",
                    self.settings.service_account_ref
                ))
            })?;
        let unavailable = |retry_after_s: Option<u64>| {
            let mut result = FcmSendResult::new(Outcome::Retry, 0, Some("OAuthUnavailable"));
            result.retry_after_s = retry_after_s;
            TokenFailure::Retry(result)
        };
        let response = match self
            .http()
            .post(&self.settings.oauth_url)
            .form(&[
                ("grant_type", GRANT_TYPE),
                ("assertion", assertion.as_str()),
            ])
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) => {
                tracing::warn!(error = %error.without_url(), "Google's token endpoint did not answer");
                return Err(unavailable(None));
            }
        };
        let status = response.status().as_u16();
        let retry_after_s = outcome::retry_after(response.headers());
        let body = read_capped(response).await;
        if status == 200 {
            let Ok(token) = serde_json::from_slice::<TokenResponse>(&body) else {
                tracing::warn!("Google's token endpoint answered without an access token");
                return Err(unavailable(retry_after_s));
            };
            let lifetime = token.expires_in.unwrap_or(ASSERTION_LIFETIME_S);
            return Ok(AccessToken {
                value: token.access_token,
                obtained_s: now,
                expires_s: now + lifetime,
            });
        }
        if status == 429 || status >= 500 {
            tracing::warn!(status, "Google's token endpoint is unavailable");
            return Err(unavailable(retry_after_s));
        }
        // 400/401/403: Google refused the account (invalid_grant: a deleted
        // key, a wrong clock; invalid_client; unauthorized_client).
        let refusal = serde_json::from_slice::<OAuthError>(&body).unwrap_or(OAuthError {
            error: None,
            error_description: None,
        });
        let code = refusal.error.unwrap_or_else(|| format!("HTTP {status}"));
        let description: String = refusal
            .error_description
            .unwrap_or_default()
            .chars()
            .take(200)
            .collect();
        Err(TokenFailure::Error(PushError::invalid(format!(
            "Google refused the service account {} ({code}{}{description})",
            account.client_email,
            if description.is_empty() { "" } else { ": " },
        ))))
    }

    /// The token that FCM answered 401 to: drop it, unless a newer one
    /// replaced it already.
    async fn expire(&self, failed: &str) {
        let mut accounts = self.accounts.lock().await;
        if let Some(auth) = accounts.auth.as_mut()
            && auth
                .token
                .as_ref()
                .is_some_and(|token| token.value == failed)
        {
            auth.token = None;
        }
    }

    pub async fn send(&self, request: &FcmSendRequest) -> Result<FcmSendResult, PushError> {
        if let Some(refused) = check(request) {
            return Ok(refused);
        }
        let body = body(request);
        let http = self.http();
        let mut refreshed = false;
        loop {
            let (token, project) = match self.bearer().await {
                Ok(bearer) => bearer,
                Err(TokenFailure::Error(error)) => return Err(error),
                Err(TokenFailure::Retry(result)) => return Ok(result),
            };
            let url = format!(
                "{}/v1/projects/{project}/messages:send",
                self.settings.base_url
            );
            let response = match http
                .post(&url)
                .header(AUTHORIZATION, format!("Bearer {token}"))
                .json(&body)
                .send()
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    let reason = transport_reason(&error);
                    tracing::warn!(error = %error.without_url(), reason, "FCM request failed");
                    return Ok(FcmSendResult::new(Outcome::Retry, 0, Some(reason)));
                }
            };
            let status = response.status().as_u16();
            let retry_after_s = outcome::retry_after(response.headers());
            let bytes = read_capped(response).await;
            if status == 200 {
                let name = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|v| v.get("name").and_then(Value::as_str).map(str::to_owned));
                let mut result = FcmSendResult::new(Outcome::Sent, 200, None);
                result.name = name;
                return Ok(result);
            }
            let error = FcmError::parse(&bytes);
            if error.is_stale_oauth(status) && !refreshed {
                refreshed = true;
                self.expire(&token).await;
                continue;
            }
            let reason = error.reason();
            let outcome = match outcome::fcm(status, &error) {
                Verdict::Outcome(outcome) => outcome,
                Verdict::Setup => {
                    let reason = reason.as_deref().unwrap_or("no reason");
                    tracing::error!(
                        status,
                        reason,
                        "FCM refused this worker's setup; check fcm.project_id, the service account's role and the APNs credentials in Firebase"
                    );
                    let hint = if error.says("SENDER_ID_MISMATCH") {
                        "the token belongs to another Firebase project than the one sent to"
                    } else if error.says("THIRD_PARTY_AUTH_ERROR") {
                        "the APNs key or certificate in the Firebase project is wrong"
                    } else {
                        "check fcm.project_id and that the service account has the role Firebase Cloud Messaging API Admin"
                    };
                    return Err(PushError::setup(format!(
                        "FCM refused this worker's setup ({status} {reason}): {hint}"
                    )));
                }
            };
            return Ok(FcmSendResult {
                outcome,
                status,
                reason,
                retry_after_s,
                name: None,
            });
        }
    }
}

/// The `messages:send` body: the caller's message with the token added.
pub fn body(request: &FcmSendRequest) -> Value {
    let mut message: Map<String, Value> = request.message.clone();
    message.insert("token".into(), Value::String(request.token.clone()));
    let mut body = json!({ "message": message });
    if request.validate_only {
        body["validate_only"] = Value::Bool(true);
    }
    body
}

/// What FCM would refuse, refused here without a request: `status: 0`, the
/// outcome `rejected` and the reason `INVALID_ARGUMENT`, for a token that
/// cannot be one (empty, too long, with spaces or control characters) and
/// for a message that names its own target. Only FCM's own answer makes a
/// token `unregistered`. The mock mode runs the same check.
pub fn check(request: &FcmSendRequest) -> Option<FcmSendResult> {
    let token = &request.token;
    if token.is_empty()
        || token.len() > MAX_TOKEN_BYTES
        || token.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Some(FcmSendResult::new(
            Outcome::Rejected,
            0,
            Some("INVALID_ARGUMENT"),
        ));
    }
    if TARGET_KEYS
        .iter()
        .any(|key| request.message.contains_key(*key))
    {
        return Some(FcmSendResult::new(
            Outcome::Rejected,
            0,
            Some("INVALID_ARGUMENT"),
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(message: Value) -> FcmSendRequest {
        FcmSendRequest {
            message: message.as_object().unwrap().clone(),
            token: "fcm-token:APA91b".into(),
            validate_only: false,
            caller_worker_id: None,
        }
    }

    #[test]
    fn the_body_adds_the_token_and_validate_only() {
        let mut request = request(json!({"data": {"k": "alert"}, "android": {"priority": "HIGH"}}));
        assert_eq!(
            body(&request),
            json!({"message": {"data": {"k": "alert"}, "android": {"priority": "HIGH"}, "token": "fcm-token:APA91b"}})
        );
        request.validate_only = true;
        assert_eq!(body(&request)["validate_only"], true);
    }

    #[test]
    fn a_message_may_not_pick_its_own_target() {
        for key in TARGET_KEYS {
            let refused = check(&request(json!({ key: "x", "data": {} }))).unwrap();
            assert_eq!(refused.outcome, Outcome::Rejected, "{key}");
        }
        assert_eq!(check(&request(json!({"data": {}}))), None);
    }

    #[test]
    fn a_malformed_token_is_rejected() {
        for token in ["", "a b", "a\nb"] {
            let mut request = request(json!({}));
            request.token = token.into();
            assert_eq!(
                check(&request).unwrap().outcome,
                Outcome::Rejected,
                "{token:?}"
            );
        }
    }

    #[test]
    fn a_service_account_is_checked_without_quoting_its_key() {
        let error = ServiceAccount::parse(
            r#"{"type":"authorized_user","private_key":"KEY","client_email":"a@b"}"#,
        )
        .unwrap_err();
        assert!(error.contains("authorized_user"));
        let error = ServiceAccount::parse(
            r#"{"type":"service_account","private_key":"-----BEGIN PRIVATE KEY-----\nSECRETBYTES\n-----END PRIVATE KEY-----\n","client_email":"a@b"}"#,
        )
        .unwrap_err();
        assert!(!error.contains("SECRETBYTES"), "{error}");
        assert!(ServiceAccount::parse("not json").is_err());
    }

    #[test]
    fn settings_default_to_googles_hosts() {
        let settings = FcmSettings::from_config(&FcmConfig {
            project_id: None,
            service_account: "env://FCM_SERVICE_ACCOUNT".into(),
            base_url: None,
            oauth_url: None,
        })
        .unwrap();
        assert_eq!(settings.base_url, FCM_URL);
        assert_eq!(settings.oauth_url, OAUTH_URL);
        assert_eq!(settings.service_account_ref, "env://FCM_SERVICE_ACCOUNT");
    }
}
