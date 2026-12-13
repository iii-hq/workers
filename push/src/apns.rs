//! APNs over HTTP/2 with token-based authentication.
//!
//! The provider token is an ES256 JWT (`kid` = Key ID, `iss` = Team ID,
//! `iat`) signed with the `.p8` auth key. One token serves every send until it
//! is 50 minutes old (APNs refuses tokens older than an hour and throttles
//! refreshes more frequent than every 20 minutes). When APNs still answers
//! `403 ExpiredProviderToken`, the token that failed is dropped and the send
//! is tried once more with a new one; that is the only retry here.

use std::sync::Arc;

use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use serde::Serialize;
use tokio::sync::Mutex;

use crate::clock::SharedClock;
use crate::config::{ApnsConfig, trim_origin};
use crate::error::PushError;
use crate::http::{read_capped, transport_reason};
use crate::outcome;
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

pub struct ApnsClient {
    settings: ApnsSettings,
    http: reqwest::Client,
    secrets: Arc<SecretCache>,
    clock: SharedClock,
    signer: Mutex<Option<Signer>>,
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
            http,
            secrets,
            clock,
            signer: Mutex::new(None),
        }
    }

    pub fn settings(&self) -> &ApnsSettings {
        &self.settings
    }

    /// Age of the provider token in use, if any.
    pub async fn jwt_age_s(&self) -> Option<u64> {
        let slot = self.signer.lock().await;
        let issued = slot.as_ref()?.issued.as_ref()?;
        Some(self.clock.now_s().saturating_sub(issued.iat))
    }

    /// The provider token for the next request, and its `iat`. A new key
    /// (the secret rotated) gets a new signer; a token is reused until
    /// [`JWT_REFRESH_S`].
    async fn bearer(&self) -> Result<(String, u64), PushError> {
        let pem = self.secrets.get(&self.settings.key_ref).await?;
        let fingerprint = pem.fingerprint();
        let now = self.clock.now_s();
        let mut slot = self.signer.lock().await;
        if slot
            .as_ref()
            .is_none_or(|signer| signer.fingerprint != fingerprint)
        {
            let key = EncodingKey::from_ec_pem(pem.expose().as_bytes()).map_err(|_| {
                PushError::invalid(format!(
                    "{} is not an APNs auth key (a PKCS#8 EC P-256 .p8 file)",
                    self.settings.key_ref
                ))
            })?;
            *slot = Some(Signer {
                fingerprint,
                key,
                issued: None,
            });
        }
        let signer = slot.as_mut().expect("set above");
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
        let mut slot = self.signer.lock().await;
        if let Some(signer) = slot.as_mut()
            && signer
                .issued
                .as_ref()
                .is_some_and(|issued| issued.iat == iat)
        {
            signer.issued = None;
        }
    }

    pub async fn send(&self, request: &ApnsSendRequest) -> Result<ApnsSendResult, PushError> {
        if let Some(refused) = check(request) {
            return Ok(refused);
        }
        let base = match request.environment {
            crate::types::ApnsEnvironment::Production => &self.settings.production,
            crate::types::ApnsEnvironment::Sandbox => &self.settings.sandbox,
        };
        let url = format!("{base}/3/device/{}", request.token);
        let body = serde_json::to_vec(&request.payload).expect("a JSON object serializes");
        let mut refreshed = false;
        loop {
            let (jwt, iat) = self.bearer().await?;
            let mut builder = self
                .http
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
            if status == 403 {
                tracing::warn!(
                    reason = reason.as_deref().unwrap_or_default(),
                    "APNs refused the provider token or the topic; check apns.team_id, apns.key_id and the key"
                );
            }
            return Ok(ApnsSendResult {
                outcome: outcome::apns(status, reason.as_deref()),
                status,
                reason,
                retry_after_s,
                apns_id,
            });
        }
    }
}

/// What APNs would refuse, refused here without a request: `status: 0` and
/// APNs' own reason. A malformed token is `unregistered` (APNs answers
/// `BadDeviceToken`), the rest `rejected`. The mock mode runs the same check.
pub fn check(request: &ApnsSendRequest) -> Option<ApnsSendResult> {
    let token = &request.token;
    if !TOKEN_HEX_LEN.contains(&token.len()) || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(ApnsSendResult::new(
            Outcome::Unregistered,
            0,
            Some("BadDeviceToken"),
        ));
    }
    let topic = &request.topic;
    if topic.is_empty() {
        return Some(ApnsSendResult::new(
            Outcome::Rejected,
            0,
            Some("MissingTopic"),
        ));
    }
    if topic.len() > MAX_TOPIC_BYTES
        || !topic
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Some(ApnsSendResult::new(Outcome::Rejected, 0, Some("BadTopic")));
    }
    if let Some(collapse_id) = &request.collapse_id
        && (collapse_id.len() > MAX_COLLAPSE_ID_BYTES
            || !collapse_id.bytes().all(|b| (0x20..=0x7e).contains(&b)))
    {
        return Some(ApnsSendResult::new(
            Outcome::Rejected,
            0,
            Some("BadCollapseId"),
        ));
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
        return Some(ApnsSendResult::new(
            Outcome::Rejected,
            0,
            Some("PayloadTooLarge"),
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ApnsEnvironment, ApnsPriority};
    use serde_json::{Map, Value, json};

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
        assert_eq!(check(&request()), None);
    }

    #[test]
    fn payload_size_is_checked_per_push_type() {
        let mut request = request();
        request.payload = payload_of(MAX_PAYLOAD_BYTES);
        assert_eq!(check(&request), None, "exactly 4096 bytes is allowed");
        request.payload = payload_of(MAX_PAYLOAD_BYTES + 1);
        let refused = check(&request).unwrap();
        assert_eq!(
            (refused.outcome, refused.status, refused.reason.as_deref()),
            (Outcome::Rejected, 0, Some("PayloadTooLarge"))
        );
        request.push_type = ApnsPushType::Voip;
        assert_eq!(check(&request), None, "VoIP allows 5120 bytes");
        request.payload = payload_of(MAX_VOIP_PAYLOAD_BYTES + 1);
        assert!(check(&request).is_some());
    }

    #[test]
    fn a_malformed_token_is_unregistered_and_never_reaches_the_url() {
        for token in [
            "",
            "abc",
            "zz".repeat(32).as_str(),
            "../../3/device/ab",
            &"a".repeat(202),
        ] {
            let mut request = request();
            request.token = token.to_owned();
            let refused = check(&request).unwrap();
            assert_eq!(refused.outcome, Outcome::Unregistered, "{token}");
            assert_eq!(refused.reason.as_deref(), Some("BadDeviceToken"));
        }
    }

    #[test]
    fn topic_and_collapse_id_are_header_safe() {
        let mut bad_topic = request();
        bad_topic.topic = "dev.iii\r\nx: y".into();
        assert_eq!(
            check(&bad_topic).unwrap().reason.as_deref(),
            Some("BadTopic")
        );
        bad_topic.topic = String::new();
        assert_eq!(
            check(&bad_topic).unwrap().reason.as_deref(),
            Some("MissingTopic")
        );
        let mut suffixed = request();
        suffixed.topic = "dev.iii.push-type.liveactivity".into();
        assert_eq!(check(&suffixed), None);
        let mut long = request();
        long.collapse_id = Some("c".repeat(65));
        assert_eq!(
            check(&long).unwrap().reason.as_deref(),
            Some("BadCollapseId")
        );
        long.collapse_id = Some("é".into());
        assert_eq!(
            check(&long).unwrap().reason.as_deref(),
            Some("BadCollapseId")
        );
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
