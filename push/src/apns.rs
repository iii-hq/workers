//! APNs over HTTP/2 with token-based authentication.
//!
//! The provider token is an ES256 JWT (`kid` = Key ID, `iss` = Team ID,
//! `iat`) signed with the `.p8` auth key. One token serves every send until it
//! is 50 minutes old (APNs refuses tokens older than an hour and throttles
//! refreshes more frequent than every 20 minutes). When APNs still answers
//! `403 ExpiredProviderToken`, the token that failed is dropped and the send
//! is tried once more with a new one; that is the only retry here. Any other
//! `403` is APNs refusing this worker's setup: the error `SETUP_INVALID`.

use std::sync::{Arc, RwLock};

use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde::Serialize;
use tokio::sync::Mutex;

use crate::clock::SharedClock;
use crate::config::{ApnsConfig, trim_origin};
use crate::error::PushError;
use crate::http::{read_capped, transport_reason};
use crate::outcome::{self, Verdict};
use crate::secrets::SecretCache;
use crate::types::{ApnsPushType, ApnsSendRequest, ApnsSendResult, Outcome};

pub const PRODUCTION_URL: &str = "https://api.push.apple.com";
pub const SANDBOX_URL: &str = "https://api.sandbox.push.apple.com";
/// A provider token is replaced once it is this old.
pub const JWT_REFRESH_S: u64 = 50 * 60;
/// APNs' payload limit, and the larger one for VoIP pushes.
pub const MAX_PAYLOAD_BYTES: usize = 4_096;
pub const MAX_VOIP_PAYLOAD_BYTES: usize = 5_120;
pub const MAX_COLLAPSE_ID_BYTES: usize = 64;
const MAX_TOPIC_BYTES: usize = 255;
/// Device tokens are 32 bytes today; Apple says the length may change.
const TOKEN_HEX_LEN: std::ops::RangeInclusive<usize> = 8..=200;
/// An `expiration_s` below this (2001-09-09) is a duration, not a time.
pub const MIN_EXPIRATION_S: u64 = 1_000_000_000;
/// How far in the past an `expiration_s` may be, for clock skew.
pub const EXPIRATION_SKEW_S: u64 = 60;

/// What a client is built from; a configuration change that leaves it equal
/// keeps the client and its token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApnsSettings {
    pub team_id: String,
    pub key_id: String,
    /// Canonical `secret://` or `env://` reference to the `.p8` contents.
    pub key_ref: String,
    pub production: String,
    pub sandbox: String,
}

impl ApnsSettings {
    pub fn from_config(config: &ApnsConfig) -> Result<Self, String> {
        Ok(Self {
            team_id: config.team_id.clone(),
            key_id: config.key_id.clone(),
            key_ref: crate::secrets::parse_reference(&config.key)?,
            production: trim_origin(
                config
                    .base_url_production
                    .as_deref()
                    .unwrap_or(PRODUCTION_URL),
            ),
            sandbox: trim_origin(config.base_url_sandbox.as_deref().unwrap_or(SANDBOX_URL)),
        })
    }
}

#[derive(Serialize)]
struct Claims<'a> {
    iss: &'a str,
    iat: u64,
}

/// An ES256 provider token. The header carries only `alg` and `kid`, as
/// Apple documents it.
pub fn sign_jwt(
    key: &EncodingKey,
    team_id: &str,
    key_id: &str,
    iat: u64,
) -> Result<String, String> {
    let mut header = Header::new(Algorithm::ES256);
    header.typ = None;
    header.kid = Some(key_id.to_owned());
    jsonwebtoken::encode(&header, &Claims { iss: team_id, iat }, key).map_err(|e| e.to_string())
}

struct Issued {
    jwt: String,
    iat: u64,
}

struct Signer {
    /// SHA-256 of the `.p8` contents the key came from.
    fingerprint: [u8; 32],
    key: EncodingKey,
    issued: Option<Issued>,
}

/// A value behind the key reference that is not a usable key.
struct Refused {
    fingerprint: [u8; 32],
    message: String,
}

#[derive(Default)]
struct Keys {
    signer: Option<Signer>,
    /// The last value that did not parse, while it is the one served. A
    /// working signer, if any, keeps signing meanwhile.
    refused: Option<Refused>,
}

pub struct ApnsClient {
    settings: ApnsSettings,
    /// Swapped when only `request_timeout_ms` changes, so the provider token
    /// survives.
    http: RwLock<reqwest::Client>,
    secrets: Arc<SecretCache>,
    clock: SharedClock,
    keys: Mutex<Keys>,
}

impl ApnsClient {
    pub fn new(
        settings: ApnsSettings,
        http: reqwest::Client,
        secrets: Arc<SecretCache>,
        clock: SharedClock,
    ) -> Self {
        Self {
            settings,
            http: RwLock::new(http),
            secrets,
            clock,
            keys: Mutex::new(Keys::default()),
        }
    }

    pub fn settings(&self) -> &ApnsSettings {
        &self.settings
    }

    /// Use `http` from the next request on; the provider token stays.
    pub fn set_http(&self, http: reqwest::Client) {
        *self.http.write().unwrap_or_else(|p| p.into_inner()) = http;
    }

    fn http(&self) -> reqwest::Client {
        self.http.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Age of the provider token in use, if any.
    pub async fn jwt_age_s(&self) -> Option<u64> {
        let keys = self.keys.lock().await;
        let issued = keys.signer.as_ref()?.issued.as_ref()?;
        Some(self.clock.now_s().saturating_sub(issued.iat))
    }

    /// Why the value behind the key reference is not used, when it is not.
    pub async fn key_error(&self) -> Option<String> {
        let keys = self.keys.lock().await;
        keys.refused.as_ref().map(|refused| refused.message.clone())
    }

    /// The provider token for the next request, and its `iat`. A new key
    /// (the secret rotated) gets a new signer; a new value that is not a key
    /// leaves the working signer in place, and is reported. A token is reused
    /// until [`JWT_REFRESH_S`].
    async fn bearer(&self) -> Result<(String, u64), PushError> {
        let pem = self.secrets.get(&self.settings.key_ref).await?;
        let fingerprint = pem.fingerprint();
        let now = self.clock.now_s();
        let mut keys = self.keys.lock().await;
        let current = keys
            .signer
            .as_ref()
            .is_some_and(|signer| signer.fingerprint == fingerprint);
        let known_bad = keys
            .refused
            .as_ref()
            .is_some_and(|refused| refused.fingerprint == fingerprint);
        if current {
            keys.refused = None;
        } else if !known_bad {
            match EncodingKey::from_ec_pem(pem.expose().as_bytes()) {
                Ok(key) => {
                    keys.signer = Some(Signer {
                        fingerprint,
                        key,
                        issued: None,
                    });
                    keys.refused = None;
                }
                Err(_) => {
                    let message = format!(
                        "{} is not an APNs auth key (a PKCS#8 EC P-256 .p8 file)",
                        self.settings.key_ref
                    );
                    tracing::error!(
                        key = self.settings.key_ref,
                        keeping_previous = keys.signer.is_some(),
                        "{message}"
                    );
                    keys.refused = Some(Refused {
                        fingerprint,
                        message,
                    });
                }
            }
        }
        let refused = keys.refused.as_ref().map(|r| r.message.clone());
        let Some(signer) = keys.signer.as_mut() else {
            return Err(PushError::invalid(refused.unwrap_or_else(|| {
                format!("{} gave no key", self.settings.key_ref)
            })));
        };
        if let Some(issued) = &signer.issued
            && now >= issued.iat
            && now - issued.iat < JWT_REFRESH_S
        {
            return Ok((issued.jwt.clone(), issued.iat));
        }
        let jwt = sign_jwt(
            &signer.key,
            &self.settings.team_id,
            &self.settings.key_id,
            now,
        )
        .map_err(|_| {
            PushError::invalid(format!(
                "{} could not sign an ES256 token (not a P-256 key?)",
                self.settings.key_ref
            ))
        })?;
        signer.issued = Some(Issued {
            jwt: jwt.clone(),
            iat: now,
        });
        Ok((jwt, now))
    }

    /// APNs answered `ExpiredProviderToken` to the token issued at `iat`:
    /// drop it, unless another send replaced it already (so concurrent
    /// failures make one new token, not one each).
    async fn expire(&self, iat: u64) {
        let mut keys = self.keys.lock().await;
        if let Some(signer) = keys.signer.as_mut()
            && signer
                .issued
                .as_ref()
                .is_some_and(|issued| issued.iat == iat)
        {
            signer.issued = None;
        }
    }

    pub async fn send(&self, request: &ApnsSendRequest) -> Result<ApnsSendResult, PushError> {
        if let Some(refused) = check(request, self.clock.now_s()) {
            return Ok(refused);
        }
        let base = match request.environment {
            crate::types::ApnsEnvironment::Production => &self.settings.production,
            crate::types::ApnsEnvironment::Sandbox => &self.settings.sandbox,
        };
        let url = format!("{base}/3/device/{}", request.token);
        let body = serde_json::to_vec(&request.payload).expect("a JSON object serializes");
        let http = self.http();
        let mut refreshed = false;
        loop {
            let (jwt, iat) = self.bearer().await?;
            let mut builder = http
                .post(&url)
                .header(AUTHORIZATION, format!("bearer {jwt}"))
                .header("apns-push-type", request.push_type.as_str())
                .header("apns-priority", u8::from(request.priority).to_string())
                .header("apns-topic", &request.topic)
                .header(CONTENT_TYPE, "application/json")
                .body(body.clone());
            if let Some(collapse_id) = &request.collapse_id {
                builder = builder.header("apns-collapse-id", collapse_id);
            }
            if let Some(expiration) = request.expiration_s {
                builder = builder.header("apns-expiration", expiration.to_string());
            }
            let response = match builder.send().await {
                Ok(response) => response,
                Err(error) => {
                    let reason = transport_reason(&error);
                    tracing::warn!(error = %error.without_url(), reason, "APNs request failed");
                    return Ok(ApnsSendResult::new(Outcome::Retry, 0, Some(reason)));
                }
            };
            let status = response.status().as_u16();
            let apns_id = response
                .headers()
                .get("apns-id")
                .and_then(|v| v.to_str().ok())
                .map(|v| v.chars().take(64).collect::<String>());
            let retry_after_s = outcome::retry_after(response.headers());
            let body = read_capped(response).await;
            let reason = (status != 200)
                .then(|| outcome::apns_reason(&body))
                .flatten();
            if status == 403 && reason.as_deref() == Some("ExpiredProviderToken") && !refreshed {
                refreshed = true;
                self.expire(iat).await;
                continue;
            }
            let outcome = match outcome::apns(status, reason.as_deref()) {
                Verdict::Outcome(outcome) => outcome,
                Verdict::Setup => {
                    let reason = reason.as_deref().unwrap_or("no reason");
                    tracing::error!(
                        status,
                        reason,
                        "APNs refused this worker's setup; check apns.team_id, apns.key_id, the key and the app's topic"
                    );
                    return Err(PushError::setup(format!(
                        "APNs refused this worker's setup ({status} {reason}): check apns.team_id, apns.key_id, the key and that the key's team may push to {}",
                        request.topic
                    )));
                }
            };
            return Ok(ApnsSendResult {
                outcome,
                status,
                reason,
                retry_after_s,
                apns_id,
            });
        }
    }
}

/// What APNs would refuse, refused here without a request: `status: 0`, the
/// outcome `rejected` and APNs' own reason (`InvalidExpiration` for an
/// `expiration_s` that is a duration or already past). The mock mode runs
/// the same check.
pub fn check(request: &ApnsSendRequest, now_s: u64) -> Option<ApnsSendResult> {
    let refuse = |reason: &str| Some(ApnsSendResult::new(Outcome::Rejected, 0, Some(reason)));
    let token = &request.token;
    if !TOKEN_HEX_LEN.contains(&token.len()) || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return refuse("BadDeviceToken");
    }
    let topic = &request.topic;
    if topic.is_empty() {
        return refuse("MissingTopic");
    }
    if topic.len() > MAX_TOPIC_BYTES
        || !topic
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return refuse("BadTopic");
    }
    if let Some(collapse_id) = &request.collapse_id
        && (collapse_id.len() > MAX_COLLAPSE_ID_BYTES
            || !collapse_id.bytes().all(|b| (0x20..=0x7e).contains(&b)))
    {
        return refuse("BadCollapseId");
    }
    // 0 is APNs' "deliver once, don't store". A small number is a TTL passed
    // by mistake; a time already gone would be dropped by APNs unseen.
    if let Some(expiration) = request.expiration_s
        && expiration != 0
        && (expiration < MIN_EXPIRATION_S || expiration.saturating_add(EXPIRATION_SKEW_S) < now_s)
    {
        return refuse("InvalidExpiration");
    }
    let limit = if request.push_type == ApnsPushType::Voip {
        MAX_VOIP_PAYLOAD_BYTES
    } else {
        MAX_PAYLOAD_BYTES
    };
    let size = serde_json::to_vec(&request.payload)
        .map(|b| b.len())
        .unwrap_or(usize::MAX);
    if size > limit {
        return refuse("PayloadTooLarge");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ApnsEnvironment, ApnsPriority};
    use serde_json::{Map, Value, json};

    const NOW: u64 = 1_765_630_000;

    fn request() -> ApnsSendRequest {
        ApnsSendRequest {
            token: "a1".repeat(32),
            topic: "dev.iii".into(),
            environment: ApnsEnvironment::Sandbox,
            push_type: ApnsPushType::Alert,
            priority: ApnsPriority::High,
            collapse_id: Some("b7f96b57f1f9d2d39a9de559cbb46444".into()),
            expiration_s: Some(1_765_633_600),
            payload: json!({"aps": {"alert": {"title": "iii", "body": "Something needs you"}}})
                .as_object()
                .unwrap()
                .clone(),
            caller_worker_id: None,
        }
    }

    fn payload_of(size: usize) -> Map<String, Value> {
        // {"p":"…"} is 8 bytes around the string.
        json!({"p": "x".repeat(size - 8)})
            .as_object()
            .unwrap()
            .clone()
    }

    #[test]
    fn a_good_request_passes() {
        assert_eq!(check(&request(), NOW), None);
    }

    #[test]
    fn payload_size_is_checked_per_push_type() {
        let mut request = request();
        request.payload = payload_of(MAX_PAYLOAD_BYTES);
        assert_eq!(check(&request, NOW), None, "exactly 4096 bytes is allowed");
        request.payload = payload_of(MAX_PAYLOAD_BYTES + 1);
        let refused = check(&request, NOW).unwrap();
        assert_eq!(
            (refused.outcome, refused.status, refused.reason.as_deref()),
            (Outcome::Rejected, 0, Some("PayloadTooLarge"))
        );
        request.push_type = ApnsPushType::Voip;
        assert_eq!(check(&request, NOW), None, "VoIP allows 5120 bytes");
        request.payload = payload_of(MAX_VOIP_PAYLOAD_BYTES + 1);
        assert!(check(&request, NOW).is_some());
    }

    #[test]
    fn a_malformed_token_is_rejected_and_never_reaches_the_url() {
        for token in [
            "",
            "abc",
            "zz".repeat(32).as_str(),
            "../../3/device/ab",
            &"a".repeat(202),
        ] {
            let mut request = request();
            request.token = token.to_owned();
            let refused = check(&request, NOW).unwrap();
            assert_eq!(refused.outcome, Outcome::Rejected, "{token}");
            assert_eq!(refused.reason.as_deref(), Some("BadDeviceToken"));
        }
    }

    #[test]
    fn topic_and_collapse_id_are_header_safe() {
        let mut bad_topic = request();
        bad_topic.topic = "dev.iii\r\nx: y".into();
        assert_eq!(
            check(&bad_topic, NOW).unwrap().reason.as_deref(),
            Some("BadTopic")
        );
        bad_topic.topic = String::new();
        assert_eq!(
            check(&bad_topic, NOW).unwrap().reason.as_deref(),
            Some("MissingTopic")
        );
        let mut suffixed = request();
        suffixed.topic = "dev.iii.push-type.liveactivity".into();
        assert_eq!(check(&suffixed, NOW), None);
        let mut long = request();
        long.collapse_id = Some("c".repeat(65));
        assert_eq!(
            check(&long, NOW).unwrap().reason.as_deref(),
            Some("BadCollapseId")
        );
        long.collapse_id = Some("é".into());
        assert_eq!(
            check(&long, NOW).unwrap().reason.as_deref(),
            Some("BadCollapseId")
        );
    }

    #[test]
    fn an_expiration_must_be_a_time_still_ahead() {
        let mut request = request();
        for (expiration, refused) in [
            (Some(0), false),
            (None, false),
            (Some(NOW + 3_600), false),
            (Some(NOW - EXPIRATION_SKEW_S), false),
            (Some(NOW - EXPIRATION_SKEW_S - 1), true),
            (Some(3_600), true),
            (Some(MIN_EXPIRATION_S - 1), true),
        ] {
            request.expiration_s = expiration;
            let answer = check(&request, NOW);
            assert_eq!(answer.is_some(), refused, "{expiration:?}");
            if let Some(answer) = answer {
                assert_eq!(
                    (answer.outcome, answer.status, answer.reason.as_deref()),
                    (Outcome::Rejected, 0, Some("InvalidExpiration"))
                );
            }
        }
    }

    #[test]
    fn settings_default_to_apples_hosts() {
        let settings = ApnsSettings::from_config(&ApnsConfig {
            team_id: "ABCDE12345".into(),
            key_id: "KEY1234567".into(),
            key: "SECRET://APNS_KEY_P8".into(),
            base_url_production: None,
            base_url_sandbox: Some("https://127.0.0.1:49667/".into()),
        })
        .unwrap();
        assert_eq!(settings.production, PRODUCTION_URL);
        assert_eq!(settings.sandbox, "https://127.0.0.1:49667");
        assert_eq!(settings.key_ref, "secret://APNS_KEY_P8");
    }
}
