//! The wire shapes of every `push::*` function: requests, results, the
//! `push::on-token-dead` event, `push::status` and the mock functions.
//!
//! Requests are closed (`deny_unknown_fields`, so `additionalProperties:
//! false` in their schemas) but accept the `_caller_worker_id` the engine
//! stamps into every invocation payload; that field is hidden from the schema
//! and never serialized back.

use schemars::JsonSchema;
use schemars::r#gen::SchemaGenerator;
use schemars::schema::{InstanceType, Schema, SchemaObject};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Which provider a message went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Apns,
    Fcm,
}

impl Provider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Apns => "apns",
            Self::Fcm => "fcm",
        }
    }
}

/// What the caller should do next with a message.
///
/// - `sent`: the provider accepted it.
/// - `unregistered`: the device token will never work again (the app was
///   removed, the token expired or belongs to another app or project). Drop
///   the token; `push::on-token-dead` was called.
/// - `retry`: a temporary failure (throttling, the provider's own errors, the
///   network). Send it again later, after `retry_after_s` when present.
/// - `rejected`: the provider refuses this message as it is (too large, a bad
///   header, a bad topic). Sending it again will fail the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Sent,
    Unregistered,
    Retry,
    Rejected,
}

/// The APNs environment a device token belongs to: `production` for App Store,
/// TestFlight and Developer ID builds, `sandbox` for builds signed for
/// development.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ApnsEnvironment {
    Production,
    Sandbox,
}

/// The `apns-push-type` header. Every type that token-based authentication
/// supports; `mdm` needs a certificate and is not offered. A type other than
/// `alert` and `background` usually needs a topic suffix (`.voip`,
/// `.push-type.liveactivity`, …), which the caller puts in `topic`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ApnsPushType {
    Alert,
    Background,
    Location,
    Voip,
    Complication,
    Fileprovider,
    Liveactivity,
    Pushtotalk,
    Widgets,
    Controls,
}

impl ApnsPushType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Alert => "alert",
            Self::Background => "background",
            Self::Location => "location",
            Self::Voip => "voip",
            Self::Complication => "complication",
            Self::Fileprovider => "fileprovider",
            Self::Liveactivity => "liveactivity",
            Self::Pushtotalk => "pushtotalk",
            Self::Widgets => "widgets",
            Self::Controls => "controls",
        }
    }
}

/// The `apns-priority` header: `10` delivers at once, `5` lets the device
/// save power (required for `background`), `1` saves the most power.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum ApnsPriority {
    High,
    Normal,
    Low,
}

impl TryFrom<u8> for ApnsPriority {
    type Error = String;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            10 => Ok(Self::High),
            5 => Ok(Self::Normal),
            1 => Ok(Self::Low),
            other => Err(format!("priority must be 10, 5 or 1, got {other}")),
        }
    }
}

impl From<ApnsPriority> for u8 {
    fn from(value: ApnsPriority) -> Self {
        match value {
            ApnsPriority::High => 10,
            ApnsPriority::Normal => 5,
            ApnsPriority::Low => 1,
        }
    }
}

impl JsonSchema for ApnsPriority {
    fn schema_name() -> String {
        "ApnsPriority".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let mut schema = SchemaObject {
            instance_type: Some(InstanceType::Integer.into()),
            enum_values: Some(vec![json!(10), json!(5), json!(1)]),
            ..SchemaObject::default()
        };
        schema.metadata().description = Some(
            "apns-priority: 10 delivers at once, 5 lets the device save power (required for background), 1 saves the most power.".into(),
        );
        schema.into()
    }
}

/// `push::apns::send`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApnsSendRequest {
    /// The device token the app got from `registerForRemoteNotifications`, in
    /// hex.
    pub token: String,
    /// `apns-topic`: the app's bundle id, plus the suffix the push type needs.
    pub topic: String,
    /// Which APNs environment the token belongs to.
    pub environment: ApnsEnvironment,
    /// `apns-push-type`.
    pub push_type: ApnsPushType,
    /// `apns-priority`.
    pub priority: ApnsPriority,
    /// `apns-collapse-id`: a new notification with the same id replaces the
    /// shown one. At most 64 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapse_id: Option<String>,
    /// `apns-expiration`: the UNIX time, in seconds, after which APNs stops
    /// trying to deliver. `0` means deliver once, now, and don't store it.
    /// Omitted, APNs applies its own storage policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiration_s: Option<u64>,
    /// The JSON payload (`aps` and custom keys). At most 4,096 bytes
    /// serialized (5,120 for `voip`).
    pub payload: Map<String, Value>,
    #[serde(rename = "_caller_worker_id", default, skip_serializing)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

/// What `push::apns::send` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApnsSendResult {
    pub outcome: Outcome,
    /// APNs' HTTP status; `0` when the message never reached APNs (refused
    /// by the checks here, or a network failure).
    pub status: u16,
    /// APNs' `reason` (`BadDeviceToken`, `Unregistered`, …), or the same
    /// spelling for a refusal made here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// From a `Retry-After` header, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_s: Option<u64>,
    /// The `apns-id` APNs gave the notification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apns_id: Option<String>,
}

impl ApnsSendResult {
    pub fn new(outcome: Outcome, status: u16, reason: Option<&str>) -> Self {
        Self {
            outcome,
            status,
            reason: reason.map(str::to_owned),
            retry_after_s: None,
            apns_id: None,
        }
    }
}

/// `push::fcm::send`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FcmSendRequest {
    /// An FCM HTTP v1 `Message` without its target: no `token`, `topic` or
    /// `condition` (`data`, `notification`, `android`, `apns`, `webpush`,
    /// `fcm_options`).
    pub message: Map<String, Value>,
    /// The registration token the app got from `FirebaseMessaging.getToken`.
    pub token: String,
    /// Ask FCM to check the message without delivering it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub validate_only: bool,
    #[serde(rename = "_caller_worker_id", default, skip_serializing)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

/// What `push::fcm::send` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FcmSendResult {
    pub outcome: Outcome,
    /// FCM's HTTP status; `0` when the message never reached FCM (refused by
    /// the checks here, no OAuth token, or a network failure).
    pub status: u16,
    /// FCM's error code (`UNREGISTERED`, `QUOTA_EXCEEDED`, …), else its
    /// status (`INVALID_ARGUMENT`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// From a `Retry-After` header, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_s: Option<u64>,
    /// The message name FCM gave (`projects/<id>/messages/<id>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl FcmSendResult {
    pub fn new(outcome: Outcome, status: u16, reason: Option<&str>) -> Self {
        Self {
            outcome,
            status,
            reason: reason.map(str::to_owned),
            retry_after_s: None,
            name: None,
        }
    }
}

/// `push::on-token-dead`: called after every `unregistered` outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TokenDeadEvent {
    pub provider: Provider,
    /// Lowercase hex SHA-256 of the token, exactly as it was passed.
    pub token_sha256: String,
    /// The provider's reason (`Unregistered`, `BadDeviceToken`,
    /// `UNREGISTERED`, …).
    pub reason: String,
    pub at_ms: u64,
    #[serde(rename = "_caller_worker_id", default, skip_serializing)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

/// A request without fields (`push::status`).
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyRequest {
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

/// `live` sends to Apple and Google; `mock` sends nothing and records.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Live,
    Mock,
}

/// What `push::status` answers. No credential, token or key in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusResponse {
    pub mode: Mode,
    pub apns: ApnsStatus,
    pub fcm: FcmStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApnsStatus {
    /// `apns` is in the configuration.
    pub configured: bool,
    /// Age of the provider token in use; `null` before the first send.
    pub jwt_age_s: Option<u64>,
    /// Why the value behind `apns.key` is not used (it does not parse); a
    /// working key from before keeps signing meanwhile. Never the value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FcmStatus {
    /// `fcm` is in the configuration.
    pub configured: bool,
    /// Age of the OAuth access token in use; `null` before the first send.
    pub token_age_s: Option<u64>,
    /// Why the value behind `fcm.service_account` is not used (it does not
    /// parse); a working account from before keeps serving meanwhile. Never
    /// the value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_error: Option<String>,
}

/// `push::mock::sent`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MockSentRequest {
    /// Only this provider's messages.
    #[serde(default)]
    pub provider: Option<Provider>,
    /// Empty the record after reading it.
    #[serde(default)]
    pub clear: bool,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

/// What `push::mock::sent` answers, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MockSentResponse {
    pub sent: Vec<MockSent>,
}

/// One message that reached the mock provider. The device token is kept
/// only as its hash and its last characters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MockSent {
    /// Increases by one per message, from 1.
    pub seq: u64,
    pub at_ms: u64,
    pub provider: Provider,
    /// Lowercase hex SHA-256 of the token, as `push::on-token-dead` names it.
    pub token_sha256: String,
    /// The token's last 6 characters (fewer for a shorter token).
    pub token_tail: String,
    /// The `push::apns::send` input without the token, for an APNs message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apns: Option<MockApns>,
    /// The `push::fcm::send` input without the token, for an FCM message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fcm: Option<MockFcm>,
    /// What the send answered.
    pub outcome: Outcome,
    pub status: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A `push::apns::send` input as the mock keeps it: everything but the token.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MockApns {
    pub topic: String,
    pub environment: ApnsEnvironment,
    pub push_type: ApnsPushType,
    pub priority: ApnsPriority,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapse_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiration_s: Option<u64>,
    pub payload: Map<String, Value>,
}

impl From<&ApnsSendRequest> for MockApns {
    fn from(request: &ApnsSendRequest) -> Self {
        Self {
            topic: request.topic.clone(),
            environment: request.environment,
            push_type: request.push_type,
            priority: request.priority,
            collapse_id: request.collapse_id.clone(),
            expiration_s: request.expiration_s,
            payload: request.payload.clone(),
        }
    }
}

/// A `push::fcm::send` input as the mock keeps it: everything but the token.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MockFcm {
    pub message: Map<String, Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub validate_only: bool,
}

impl From<&FcmSendRequest> for MockFcm {
    fn from(request: &FcmSendRequest) -> Self {
        Self {
            message: request.message.clone(),
            validate_only: request.validate_only,
        }
    }
}

/// `push::mock::script`: the next outcomes of one provider, in order. A
/// message with nothing scripted is `sent`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MockScriptRequest {
    pub provider: Provider,
    pub outcomes: Vec<ScriptedOutcome>,
    /// Drop what was scripted before (with `outcomes: []`, clears the script).
    #[serde(default)]
    pub replace: bool,
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

/// One scripted answer. `status` and `reason` default to what the provider
/// answers for that outcome (APNs `410 Unregistered`, FCM `404
/// UNREGISTERED`, …).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScriptedOutcome {
    pub outcome: Outcome,
    #[serde(default)]
    pub status: Option<u16>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub retry_after_s: Option<u64>,
}

/// What `push::mock::script` answers: the outcomes still scripted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MockScriptResponse {
    pub apns: usize,
    pub fcm: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema<T: JsonSchema>() -> Value {
        serde_json::to_value(schemars::schema_for!(T)).unwrap()
    }

    fn apns_request() -> Value {
        json!({
            "token": "ab12", "topic": "dev.iii", "environment": "sandbox",
            "push_type": "alert", "priority": 10, "payload": {"aps": {}}
        })
    }

    #[test]
    fn requests_are_closed_and_hide_the_engine_stamped_caller() {
        for schema in [
            schema::<ApnsSendRequest>(),
            schema::<FcmSendRequest>(),
            schema::<TokenDeadEvent>(),
            schema::<EmptyRequest>(),
            schema::<MockSentRequest>(),
            schema::<MockScriptRequest>(),
        ] {
            assert_eq!(schema["additionalProperties"], false, "{schema}");
            assert!(schema["properties"].get("_caller_worker_id").is_none());
        }
        let mut stamped = apns_request();
        stamped["_caller_worker_id"] = json!("worker-1");
        let request: ApnsSendRequest = serde_json::from_value(stamped).unwrap();
        assert_eq!(request.caller_worker_id.as_deref(), Some("worker-1"));
        let back = serde_json::to_value(&request).unwrap();
        assert!(back.get("_caller_worker_id").is_none());
        serde_json::from_value::<EmptyRequest>(json!({"_caller_worker_id": "w"})).unwrap();
    }

    #[test]
    fn unknown_fields_are_refused() {
        let mut extra = apns_request();
        extra["apns_topic"] = json!("dev.iii");
        assert!(serde_json::from_value::<ApnsSendRequest>(extra).is_err());
        assert!(serde_json::from_value::<EmptyRequest>(json!({"x": 1})).is_err());
    }

    #[test]
    fn results_are_closed() {
        for schema in [
            schema::<ApnsSendResult>(),
            schema::<FcmSendResult>(),
            schema::<StatusResponse>(),
            schema::<MockSentResponse>(),
            schema::<MockScriptResponse>(),
        ] {
            assert_eq!(schema["additionalProperties"], false, "{schema}");
        }
    }

    #[test]
    fn priority_takes_only_apples_values() {
        for (value, priority) in [
            (10, ApnsPriority::High),
            (5, ApnsPriority::Normal),
            (1, ApnsPriority::Low),
        ] {
            let mut request = apns_request();
            request["priority"] = json!(value);
            let parsed: ApnsSendRequest = serde_json::from_value(request).unwrap();
            assert_eq!(parsed.priority, priority);
            assert_eq!(serde_json::to_value(parsed.priority).unwrap(), json!(value));
        }
        let mut request = apns_request();
        request["priority"] = json!(7);
        assert!(serde_json::from_value::<ApnsSendRequest>(request).is_err());
        let schema = schema::<ApnsSendRequest>();
        let priority = &schema["definitions"]["ApnsPriority"];
        assert_eq!(priority["enum"], json!([10, 5, 1]));
    }

    #[test]
    fn optional_fields_are_omitted_from_results() {
        let result = ApnsSendResult::new(Outcome::Sent, 200, None);
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            json!({"outcome": "sent", "status": 200})
        );
        let status = StatusResponse {
            mode: Mode::Live,
            apns: ApnsStatus {
                configured: false,
                jwt_age_s: None,
                key_error: None,
            },
            fcm: FcmStatus {
                configured: true,
                token_age_s: Some(5),
                key_error: Some("env://SA has no client_email".into()),
            },
        };
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            json!({"mode": "live", "apns": {"configured": false, "jwt_age_s": null},
                   "fcm": {"configured": true, "token_age_s": 5,
                           "key_error": "env://SA has no client_email"}})
        );
    }

    #[test]
    fn validate_only_is_sent_only_when_true() {
        let request: FcmSendRequest =
            serde_json::from_value(json!({"message": {"data": {}}, "token": "t"})).unwrap();
        assert!(!request.validate_only);
        assert!(
            serde_json::to_value(&request)
                .unwrap()
                .get("validate_only")
                .is_none()
        );
    }
}
