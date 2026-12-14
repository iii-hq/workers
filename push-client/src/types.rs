//! The wire shapes of every `push-client::*` function.
//!
//! Requests are closed (`deny_unknown_fields`, so `additionalProperties:
//! false` in their schemas) but accept the `_caller_worker_id` the engine
//! stamps into every invocation payload; that field is hidden from the schema
//! and never serialized back.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The device's operating system, as the app reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Ios,
    Ipados,
    Macos,
    Android,
}

/// What a message does on the device: a new alert, a silent update of the
/// notification shown, or a clear that removes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Alert,
    Update,
    Clear,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Alert => "alert",
            Self::Update => "update",
            Self::Clear => "clear",
        }
    }
}

/// Whether deliveries still go to a device. `corrupt` (only in
/// `push-client::devices::list`): a stored registration this version can't
/// read; `remove` deletes it and `register` may overwrite it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DeviceState {
    Active,
    Dead,
    Corrupt,
}

/// Why a device stopped receiving: the relay answered `401` (the sender was
/// revoked), `404` (the relay does not know the handle) or `410` (the
/// device's push token is dead). The app heals each by registering again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeadReason {
    SenderRevoked,
    HandleUnknown,
    TokenDead,
}

impl DeadReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SenderRevoked => "sender_revoked",
            Self::HandleUnknown => "handle_unknown",
            Self::TokenDead => "token_dead",
        }
    }
}

/// `push-client::devices::register`: what the app hands this engine after it
/// made a sender at the relay and a key for this engine. Its `Debug` prints
/// no credential.
#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisterRequest {
    /// The app's id for this device (stable per install), 1-128 of
    /// `A-Z a-z 0-9 . _ : -`. A new registration under the same id replaces
    /// the old one.
    pub device_id: String,
    /// What the person calls the device ("Pixel 9 · 3f2a"), at most 120
    /// characters. Shown in `push-client::devices::list` only.
    pub label: String,
    pub platform: Platform,
    /// The relay's base URL (`https://push.iii.dev`). Its host must be in the
    /// configuration's `allowed_relay_hosts`; plain `http` only to a loopback
    /// host.
    pub relay_url: String,
    /// The device's relay handle (`h1_` + 26 lowercase base32).
    pub handle: String,
    /// The sender the app made for this engine (`s1_` + 16 lowercase base32).
    pub sender_id: String,
    /// Its secret (`ss1_` + 52 lowercase base32), sent as the bearer.
    pub sender_secret: String,
    /// The key's id (`k1_` + 1-52 lowercase letters or digits).
    pub kid: String,
    /// The AES-256 key, standard base64 of 32 bytes.
    pub key: String,
    /// Replacing an active registration of this `device_id` needs the
    /// sender secret it holds now: here, or as `sender_secret` when the
    /// sender is unchanged. A dead, unreadable or new device needs none.
    #[serde(default)]
    pub current_sender_secret: Option<String>,
    #[serde(rename = "_caller_worker_id", default, skip_serializing)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

impl std::fmt::Debug for RegisterRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegisterRequest")
            .field("device_id", &self.device_id)
            .field("platform", &self.platform)
            .field("kid", &self.kid)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisterResponse {
    pub device_id: String,
    /// The registration's revision: it grows with every change of this
    /// device (a new registration, the device marked dead).
    pub revision: u64,
}

/// A request without fields.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyRequest {
    #[serde(rename = "_caller_worker_id", default, skip_serializing)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

/// One device in `push-client::devices::list`. No credential in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceInfo {
    pub device_id: String,
    /// Empty for a `corrupt` record.
    pub label: String,
    /// Absent only for a `corrupt` record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<Platform>,
    pub state: DeviceState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_reason: Option<DeadReason>,
    /// When the relay last accepted a message for it (epoch ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ok_ms: Option<i64>,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListResponse {
    pub devices: Vec<DeviceInfo>,
}

/// `push-client::devices::remove` and `push-client::test`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceRequest {
    pub device_id: String,
    #[serde(rename = "_caller_worker_id", default, skip_serializing)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveResponse {
    /// `false` when no such device was registered.
    pub removed: bool,
}

/// `push-client::send`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendRequest {
    /// What the message replaces on each device: messages with the same
    /// `collapse` share one notification (the harness passes the
    /// conversation's root session id). 1-256 bytes.
    pub collapse: String,
    pub kind: Kind,
    /// How long the relay and the provider may keep trying, 0-86,400
    /// seconds (`0`: now or never).
    pub ttl_s: u32,
    /// What the app decrypts, besides `v`, `kind` and `at_ms`, which this
    /// worker sets. Over 2,560 bytes once encoded, `item.summary` is cut
    /// first, then `quick` dropped.
    pub payload: Map<String, Value>,
    /// Only these devices; every active device when absent.
    #[serde(default)]
    pub devices: Option<Vec<String>>,
    #[serde(rename = "_caller_worker_id", default, skip_serializing)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendResponse {
    /// Deliveries queued: one per active device.
    pub queued: u32,
}

/// The encrypted payload as the relay carries it (contract §10.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    /// `1`.
    pub v: u8,
    pub kid: String,
    /// The 12-byte nonce, standard base64.
    pub n: String,
    /// The ciphertext and its 16-byte tag, standard base64.
    pub c: String,
}

/// `push-client::deliver`: the queue's message, one per device. It carries
/// no credential: the handle, the sender and the relay are read from the
/// registration when it runs.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeliverRequest {
    /// This device's copy of the message: stable across retries, sent to
    /// the relay as `idempotency_key`.
    pub message_id: String,
    /// The send's sequence: it grows with every send, so a message older
    /// than one already posted for the same device and collapse id is
    /// dropped (an alert never lands after its clear).
    pub seq: u64,
    /// Attempts made so far (the backoff grows with it).
    #[serde(default)]
    pub attempt: u32,
    pub device_id: String,
    /// The registration's revision the message was encrypted for; a device
    /// registered again (or marked dead) since drops it.
    pub revision: u64,
    pub kind: Kind,
    /// 32 lowercase hex characters, per device (contract §10.2).
    pub collapse_id: String,
    pub ttl_s: u32,
    /// When the message is no longer worth sending (epoch ms).
    pub expires_ms: i64,
    pub e: Envelope,
    #[serde(rename = "_caller_worker_id", default, skip_serializing)]
    #[schemars(skip)]
    pub caller_worker_id: Option<String>,
}

/// What became of one delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryState {
    /// The relay queued it (`202`).
    Sent,
    /// The relay refused it for good (`400`, a rate limit for the day, any
    /// other `4xx`), or the relay's host is no longer allowed.
    Dropped,
    /// The relay said the device can't receive (`401`, `404`, `410`): the
    /// device is marked dead.
    Dead,
    /// Past its TTL before the relay took it.
    Expired,
    /// The device was removed, registered again or marked dead since, or a
    /// newer message for the same notification was posted.
    Superseded,
    /// Kept to try again later (a relay's `Retry-After`, a backoff).
    Requeued,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeliverResponse {
    pub state: DeliveryState,
    /// The relay's HTTP status; `0` when it was not asked.
    pub status: u16,
    /// The relay's error code (`invalid`, `too_large`, `rate_limited`, …) or
    /// why nothing was posted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_id: Option<String>,
}

/// `push-client::on-device-changed`: a device was registered, replaced,
/// marked dead or removed. Ids and the revision only: read
/// `push-client::devices::list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceChangedEvent {
    pub device_id: String,
    pub revision: u64,
}

/// `push-client::stats`: what deliveries came to since this process started.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatsResponse {
    pub sent: u64,
    pub requeued: u64,
    /// Past their TTL before the relay took them (never dead-lettered
    /// before).
    pub expired: u64,
    pub dropped: u64,
    pub dead: u64,
    pub superseded: u64,
}
