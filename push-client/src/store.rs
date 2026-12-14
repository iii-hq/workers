//! What this worker keeps, in the `state` worker, in three scopes it claims
//! as its private namespace (`state::claim-namespace`):
//!
//! - `push-client`: the device registrations, key `device:<device_id>`;
//! - `push-client-posted`: per device and collapse id, the newest message
//!   sequence posted to the relay (`posted:<device_id>:<collapse_id>`), so a
//!   delayed message never lands after a newer one;
//! - `push-client-delayed`: deliveries waiting for a relay's `Retry-After`
//!   or a backoff (`delayed:<message_id>`), queued again when due.
//!
//! A claimed scope leaves the public `state::*` functions and
//! `state::on-changed`. The accessors the claim registers
//! (`push-client::state::{get, list, compare-and-set}`) are ordinary,
//! trace-hidden functions: other workers on the engine can call them (they
//! are trusted), and the permission file denies them to agents. The state
//! worker offers no scope only the claimant's connection can read.
//!
//! Every write is a compare-and-set against the value read, so concurrent
//! writers never lose each other.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iii_sdk::{CallRequest, IIIClient};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::types::{DeadReason, DeliverRequest, DeviceInfo, DeviceState, Platform};

pub const SCOPE: &str = "push-client";
pub const POSTED_SCOPE: &str = "push-client-posted";
pub const DELAYED_SCOPE: &str = "push-client-delayed";
pub const CLAIM_ID: &str = "state::claim-namespace";
pub const GET_ID: &str = "push-client::state::get";
pub const LIST_ID: &str = "push-client::state::list";
pub const CAS_ID: &str = "push-client::state::compare-and-set";
const STATE_TIMEOUT_MS: u64 = 10_000;

/// One device as this engine keeps it. Its `Debug` prints no credential.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    pub device_id: String,
    pub label: String,
    pub platform: Platform,
    /// The relay's base URL, normalized (`config::relay_base`).
    pub relay_url: String,
    pub handle: String,
    pub sender_id: String,
    pub sender_secret: String,
    pub kid: String,
    /// Standard base64 of the 32-byte key.
    pub key: String,
    pub state: DeviceState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_reason: Option<DeadReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ok_ms: Option<i64>,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub revision: u64,
}

impl std::fmt::Debug for Registration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registration")
            .field("device_id", &self.device_id)
            .field("platform", &self.platform)
            .field("kid", &self.kid)
            .field("state", &self.state)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl Registration {
    /// What `push-client::devices::list` shows: no credential.
    pub fn info(&self) -> DeviceInfo {
        DeviceInfo {
            device_id: self.device_id.clone(),
            label: self.label.clone(),
            platform: Some(self.platform),
            state: self.state,
            dead_reason: self.dead_reason,
            last_ok_ms: self.last_ok_ms,
            revision: self.revision,
        }
    }

    /// The same credentials and relay: registering this again changes
    /// nothing but the label.
    pub fn same_target(&self, other: &Registration) -> bool {
        self.relay_url == other.relay_url
            && self.handle == other.handle
            && self.sender_id == other.sender_id
            && self.sender_secret == other.sender_secret
            && self.kid == other.kid
            && self.key == other.key
    }
}

/// A registration and the exact value it was read from (what a
/// compare-and-set must expect). Its `Debug` leaves the value out: it holds
/// the credentials.
#[derive(Clone)]
pub struct Stored {
    pub record: Registration,
    pub raw: Value,
}

impl std::fmt::Debug for Stored {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stored")
            .field("record", &self.record)
            .field("raw", &"<redacted>")
            .finish()
    }
}

/// A stored device: readable, or a value this version can't read.
#[derive(Clone)]
#[allow(clippy::large_enum_variant)] // short-lived, one per device read
pub enum Device {
    Valid(Stored),
    /// Listed as `state: corrupt`; `remove` deletes it and `register` may
    /// overwrite it.
    Corrupt {
        device_id: String,
        raw: Value,
    },
}

impl std::fmt::Debug for Device {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Valid(stored) => f.debug_tuple("Valid").field(stored).finish(),
            Self::Corrupt { device_id, .. } => f
                .debug_struct("Corrupt")
                .field("device_id", device_id)
                .field("raw", &"<redacted>")
                .finish(),
        }
    }
}

impl Device {
    pub fn raw(&self) -> &Value {
        match self {
            Self::Valid(stored) => &stored.raw,
            Self::Corrupt { raw, .. } => raw,
        }
    }

    pub fn device_id(&self) -> &str {
        match self {
            Self::Valid(stored) => &stored.record.device_id,
            Self::Corrupt { device_id, .. } => device_id,
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self, Self::Valid(s) if s.record.state == DeviceState::Active)
    }

    pub fn info(&self) -> DeviceInfo {
        match self {
            Self::Valid(stored) => stored.record.info(),
            Self::Corrupt { device_id, .. } => DeviceInfo {
                device_id: device_id.clone(),
                label: String::new(),
                platform: None,
                state: DeviceState::Corrupt,
                dead_reason: None,
                last_ok_ms: None,
                revision: 0,
            },
        }
    }
}

/// The newest message posted for one device and collapse id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Posted {
    pub device_id: String,
    pub collapse_id: String,
    pub seq: u64,
    pub at_ms: i64,
}

/// A delivery waiting until `due_ms` (no credential: the queue message).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Delayed {
    pub message_id: String,
    pub due_ms: i64,
    pub message: DeliverRequest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The `state` worker did not answer or refused.
    Unavailable(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(detail) => write!(f, "state unavailable: {detail}"),
        }
    }
}

/// A key-value store with compare-and-set: the state worker's private
/// accessors, or memory in tests. A stored `null` reads as absent.
#[async_trait]
pub trait Kv: Send + Sync {
    async fn get(&self, scope: &str, key: &str) -> Result<Option<Value>, StoreError>;
    async fn list(&self, scope: &str) -> Result<Vec<Value>, StoreError>;
    /// Write `value` (`None` deletes) when the stored value is still
    /// `expected` (`None`: absent). `false` when it changed meanwhile.
    async fn compare_and_set(
        &self,
        scope: &str,
        key: &str,
        expected: Option<&Value>,
        value: Option<&Value>,
    ) -> Result<bool, StoreError>;
}

pub fn key(device_id: &str) -> String {
    format!("device:{device_id}")
}

fn posted_key(device_id: &str, collapse_id: &str) -> String {
    format!("posted:{device_id}:{collapse_id}")
}

fn delayed_key(message_id: &str) -> String {
    format!("delayed:{message_id}")
}

/// A stored device value; `None` for one that names no device id.
fn parse(raw: Value, device_id: Option<&str>) -> Option<Device> {
    match serde_json::from_value::<Registration>(raw.clone()) {
        Ok(record) => Some(Device::Valid(Stored { record, raw })),
        Err(error) => {
            let device_id = device_id.map(str::to_owned).or_else(|| {
                raw.get("device_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
            match device_id {
                Some(device_id) => {
                    tracing::warn!(%device_id, %error, "an unreadable device registration");
                    Some(Device::Corrupt { device_id, raw })
                }
                None => {
                    tracing::warn!(%error, "skipping an unreadable value that names no device");
                    None
                }
            }
        }
    }
}

/// The records over a [`Kv`].
#[derive(Clone)]
pub struct Store {
    kv: Arc<dyn Kv>,
}

impl Store {
    pub fn new(kv: Arc<dyn Kv>) -> Self {
        Self { kv }
    }

    /// A device as stored, readable or not.
    pub async fn entry(&self, device_id: &str) -> Result<Option<Device>, StoreError> {
        Ok(self
            .kv
            .get(SCOPE, &key(device_id))
            .await?
            .and_then(|raw| parse(raw, Some(device_id))))
    }

    /// A readable device.
    pub async fn get(&self, device_id: &str) -> Result<Option<Stored>, StoreError> {
        Ok(match self.entry(device_id).await? {
            Some(Device::Valid(stored)) => Some(stored),
            _ => None,
        })
    }

    /// Every device as stored.
    pub async fn entries(&self) -> Result<Vec<Device>, StoreError> {
        Ok(self
            .kv
            .list(SCOPE)
            .await?
            .into_iter()
            .filter_map(|raw| parse(raw, None))
            .collect())
    }

    /// Every readable device.
    pub async fn list(&self) -> Result<Vec<Stored>, StoreError> {
        Ok(self
            .entries()
            .await?
            .into_iter()
            .filter_map(|device| match device {
                Device::Valid(stored) => Some(stored),
                Device::Corrupt { .. } => None,
            })
            .collect())
    }

    pub async fn compare_and_set(
        &self,
        device_id: &str,
        expected: Option<&Value>,
        value: Option<&Registration>,
    ) -> Result<bool, StoreError> {
        let value = value.map(|v| serde_json::to_value(v).expect("a registration serializes"));
        self.kv
            .compare_and_set(SCOPE, &key(device_id), expected, value.as_ref())
            .await
    }

    /// The newest message posted for this device and collapse id, and the
    /// value it was read from.
    pub async fn posted(
        &self,
        device_id: &str,
        collapse_id: &str,
    ) -> Result<Option<(Posted, Value)>, StoreError> {
        let raw = self
            .kv
            .get(POSTED_SCOPE, &posted_key(device_id, collapse_id))
            .await?;
        Ok(raw.and_then(|raw| {
            serde_json::from_value::<Posted>(raw.clone())
                .ok()
                .map(|posted| (posted, raw))
        }))
    }

    pub async fn set_posted(
        &self,
        expected: Option<&Value>,
        posted: &Posted,
    ) -> Result<bool, StoreError> {
        let value = serde_json::to_value(posted).expect("posted serializes");
        self.kv
            .compare_and_set(
                POSTED_SCOPE,
                &posted_key(&posted.device_id, &posted.collapse_id),
                expected,
                Some(&value),
            )
            .await
    }

    pub async fn all_posted(&self) -> Result<Vec<(Posted, Value)>, StoreError> {
        Ok(self
            .kv
            .list(POSTED_SCOPE)
            .await?
            .into_iter()
            .filter_map(|raw| {
                serde_json::from_value::<Posted>(raw.clone())
                    .ok()
                    .map(|posted| (posted, raw))
            })
            .collect())
    }

    pub async fn delete_posted(&self, posted: &Posted, raw: &Value) -> Result<bool, StoreError> {
        self.kv
            .compare_and_set(
                POSTED_SCOPE,
                &posted_key(&posted.device_id, &posted.collapse_id),
                Some(raw),
                None,
            )
            .await
    }

    /// Keep a delivery until `due_ms`. A message id already waiting is
    /// replaced.
    pub async fn put_delayed(&self, delayed: &Delayed) -> Result<(), StoreError> {
        let key = delayed_key(&delayed.message_id);
        let value = serde_json::to_value(delayed).expect("a delayed delivery serializes");
        for _ in 0..4 {
            let current = self.kv.get(DELAYED_SCOPE, &key).await?;
            if self
                .kv
                .compare_and_set(DELAYED_SCOPE, &key, current.as_ref(), Some(&value))
                .await?
            {
                return Ok(());
            }
        }
        Err(StoreError::Unavailable(
            "the delayed delivery kept changing".into(),
        ))
    }

    pub async fn all_delayed(&self) -> Result<Vec<(Delayed, Value)>, StoreError> {
        Ok(self
            .kv
            .list(DELAYED_SCOPE)
            .await?
            .into_iter()
            .filter_map(|raw| match serde_json::from_value::<Delayed>(raw.clone()) {
                Ok(delayed) => Some((delayed, raw)),
                Err(error) => {
                    tracing::warn!(%error, "skipping an unreadable delayed delivery");
                    None
                }
            })
            .collect())
    }

    pub async fn delete_delayed(&self, message_id: &str, raw: &Value) -> Result<bool, StoreError> {
        self.kv
            .compare_and_set(DELAYED_SCOPE, &delayed_key(message_id), Some(raw), None)
            .await
    }
}

/// The state worker, through this worker's private namespace.
pub struct BusKv {
    iii: Arc<IIIClient>,
}

impl BusKv {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self { iii }
    }

    /// Reserve the scopes and get the accessors registered. Idempotent; a
    /// claim made by an earlier version with fewer scopes is extended.
    pub async fn claim(&self) -> Result<(), StoreError> {
        self.raw_call(
            CLAIM_ID,
            json!({
                "functions_prefix": crate::WORKER_NAME,
                "scopes": [SCOPE, POSTED_SCOPE, DELAYED_SCOPE],
            }),
        )
        .await
        .map(|_| ())
    }

    async fn raw_call(&self, function_id: &str, payload: Value) -> Result<Value, StoreError> {
        self.iii
            .call(CallRequest {
                function_id: function_id.into(),
                payload,
                action: None,
                timeout_ms: Some(STATE_TIMEOUT_MS),
            })
            .await
            .map_err(|error| StoreError::Unavailable(format!("{function_id}: {error}")))
    }

    /// Call an accessor; when it is missing (first boot, a state worker that
    /// restarted and forgot the claim) or the scope is not claimed yet,
    /// claim and try once more.
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, StoreError> {
        match self.raw_call(function_id, payload.clone()).await {
            Err(StoreError::Unavailable(detail)) if accessor_missing(&detail) => {
                self.claim().await?;
                self.raw_call(function_id, payload).await
            }
            outcome => outcome,
        }
    }
}

fn accessor_missing(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    detail.contains("not_found")
        || detail.contains("not found")
        || detail.contains("function_not_found")
        || detail.contains("invalid_scope")
}

#[async_trait]
impl Kv for BusKv {
    async fn get(&self, scope: &str, key: &str) -> Result<Option<Value>, StoreError> {
        let raw = self
            .call(GET_ID, json!({ "scope": scope, "key": key }))
            .await?;
        Ok((!raw.is_null()).then_some(raw))
    }

    async fn list(&self, scope: &str) -> Result<Vec<Value>, StoreError> {
        let raw = self.call(LIST_ID, json!({ "scope": scope })).await?;
        let values = match raw {
            Value::Array(values) => values,
            Value::Null => Vec::new(),
            other => other
                .get("values")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        };
        Ok(values.into_iter().filter(|v| !v.is_null()).collect())
    }

    async fn compare_and_set(
        &self,
        scope: &str,
        key: &str,
        expected: Option<&Value>,
        value: Option<&Value>,
    ) -> Result<bool, StoreError> {
        let mut payload = json!({
            "scope": scope,
            "key": key,
            "value": value.cloned().unwrap_or(Value::Null),
        });
        if let Some(expected) = expected {
            payload["expected"] = expected.clone();
        }
        let answer = self.call(CAS_ID, payload).await?;
        Ok(answer.get("swapped").and_then(Value::as_bool) == Some(true))
    }
}

/// In memory (tests).
#[derive(Default, Clone)]
pub struct MemoryKv(Arc<Mutex<BTreeMap<(String, String), Value>>>);

impl MemoryKv {
    /// A device's stored value.
    pub fn raw(&self, device_id: &str) -> Option<Value> {
        self.raw_in(SCOPE, &key(device_id))
    }

    pub fn raw_in(&self, scope: &str, key: &str) -> Option<Value> {
        self.0
            .lock()
            .unwrap()
            .get(&(scope.to_string(), key.to_string()))
            .cloned()
    }

    /// Store a value as is (tests of unreadable records).
    pub fn put_raw(&self, scope: &str, key: &str, value: Value) {
        self.0
            .lock()
            .unwrap()
            .insert((scope.to_string(), key.to_string()), value);
    }

    /// Every value in a scope.
    pub fn values(&self, scope: &str) -> Vec<Value> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|((s, _), _)| s == scope)
            .map(|(_, v)| v.clone())
            .collect()
    }

    pub fn count(&self, scope: &str) -> usize {
        self.0
            .lock()
            .unwrap()
            .keys()
            .filter(|(s, _)| s == scope)
            .count()
    }
}

#[async_trait]
impl Kv for MemoryKv {
    async fn get(&self, scope: &str, key: &str) -> Result<Option<Value>, StoreError> {
        Ok(self.raw_in(scope, key).filter(|v| !v.is_null()))
    }

    async fn list(&self, scope: &str) -> Result<Vec<Value>, StoreError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|((s, _), v)| s == scope && !v.is_null())
            .map(|(_, v)| v.clone())
            .collect())
    }

    async fn compare_and_set(
        &self,
        scope: &str,
        key: &str,
        expected: Option<&Value>,
        value: Option<&Value>,
    ) -> Result<bool, StoreError> {
        let mut map = self.0.lock().unwrap();
        let slot = (scope.to_string(), key.to_string());
        let current = map.get(&slot).filter(|v| !v.is_null());
        if current != expected {
            return Ok(false);
        }
        match value {
            Some(value) => {
                map.insert(slot, value.clone());
            }
            None => {
                map.remove(&slot);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a debug print of a read registration carrying its sender
    // secret and key (review item 17).
    #[test]
    fn stored_debug_redacts_the_raw_value() {
        let raw = json!({"sender_secret": "ss1_secret", "key": "AAEC"});
        let stored = Stored {
            record: serde_json::from_value(json!({
                "device_id": "dev-1", "label": "x", "platform": "ios",
                "relay_url": "https://push.iii.dev", "handle": "h1_x", "sender_id": "s1_x",
                "sender_secret": "ss1_secret", "kid": "k1_x", "key": "AAEC",
                "state": "active", "created_ms": 1, "updated_ms": 1, "revision": 1
            }))
            .unwrap(),
            raw: raw.clone(),
        };
        let debug = format!("{stored:?}");
        assert!(
            !debug.contains("ss1_secret") && !debug.contains("AAEC"),
            "{debug}"
        );
        assert!(debug.contains("dev-1"));
        let corrupt = Device::Corrupt {
            device_id: "dev-2".into(),
            raw,
        };
        assert!(!format!("{corrupt:?}").contains("ss1_secret"));
    }

    // Prevents: a registration this version can't read vanishing from the
    // list, so it can be neither seen nor removed (review item 13).
    #[tokio::test]
    async fn an_unreadable_record_is_corrupt_when_it_names_a_device() {
        let kv = MemoryKv::default();
        kv.put_raw(
            SCOPE,
            &key("dev-9"),
            json!({"device_id": "dev-9", "platform": "nokia"}),
        );
        kv.put_raw(SCOPE, "device:anon", json!({"what": 1}));
        let store = Store::new(Arc::new(kv));
        let entries = store.entries().await.unwrap();
        assert_eq!(entries.len(), 1);
        assert!(matches!(&entries[0], Device::Corrupt { device_id, .. } if device_id == "dev-9"));
        assert!(store.get("dev-9").await.unwrap().is_none());
        assert!(matches!(
            store.entry("anon").await.unwrap(),
            Some(Device::Corrupt { .. })
        ));
    }
}
