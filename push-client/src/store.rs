//! Where device registrations live: the `state` worker, in the scope
//! `push-client` (key `device:<device_id>`), claimed as this worker's private
//! namespace (`state::claim-namespace`). A claimed scope leaves the public
//! `state::*` functions and `state::on-changed`, so the sender secrets and
//! keys it holds reach no change event and no console page; the accessors
//! `push-client::state::{get, list, compare-and-set}` are trace-hidden.
//!
//! Every write is a compare-and-set against the value read, so concurrent
//! registrations, removals and dead marks of one device never lose each
//! other.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iii_sdk::{CallRequest, IIIClient};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::types::{DeadReason, DeviceInfo, DeviceState, Platform};

pub const SCOPE: &str = "push-client";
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
            platform: self.platform,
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
/// compare-and-set must expect).
#[derive(Debug, Clone)]
pub struct Stored {
    pub record: Registration,
    pub raw: Value,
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

/// The registrations, by device id.
#[async_trait]
pub trait Store: Send + Sync {
    async fn get(&self, device_id: &str) -> Result<Option<Stored>, StoreError>;
    async fn list(&self) -> Result<Vec<Stored>, StoreError>;
    /// Write `value` (`None` deletes) when the stored value is still
    /// `expected` (`None`: absent). `false` when it changed meanwhile.
    async fn compare_and_set(
        &self,
        device_id: &str,
        expected: Option<&Value>,
        value: Option<&Registration>,
    ) -> Result<bool, StoreError>;
}

pub fn key(device_id: &str) -> String {
    format!("device:{device_id}")
}

/// A stored value as a registration; `None` for an empty (deleted) or
/// unreadable one.
fn parse(raw: Value) -> Option<Stored> {
    if raw.is_null() {
        return None;
    }
    match serde_json::from_value::<Registration>(raw.clone()) {
        Ok(record) => Some(Stored { record, raw }),
        Err(error) => {
            tracing::warn!(%error, "skipping an unreadable device registration");
            None
        }
    }
}

/// The state worker, through this worker's private namespace.
pub struct BusStore {
    iii: Arc<IIIClient>,
}

impl BusStore {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self { iii }
    }

    /// Reserve the scope and get the accessors registered. Idempotent.
    pub async fn claim(&self) -> Result<(), StoreError> {
        self.raw_call(
            CLAIM_ID,
            json!({ "functions_prefix": crate::WORKER_NAME, "scopes": [SCOPE] }),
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
    /// restarted and forgot the claim), claim and try once more.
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
impl Store for BusStore {
    async fn get(&self, device_id: &str) -> Result<Option<Stored>, StoreError> {
        let raw = self
            .call(GET_ID, json!({ "scope": SCOPE, "key": key(device_id) }))
            .await?;
        Ok(parse(raw))
    }

    async fn list(&self) -> Result<Vec<Stored>, StoreError> {
        let raw = self.call(LIST_ID, json!({ "scope": SCOPE })).await?;
        let values = match raw {
            Value::Array(values) => values,
            Value::Null => Vec::new(),
            other => other
                .get("values")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        };
        Ok(values.into_iter().filter_map(parse).collect())
    }

    async fn compare_and_set(
        &self,
        device_id: &str,
        expected: Option<&Value>,
        value: Option<&Registration>,
    ) -> Result<bool, StoreError> {
        let mut payload = json!({
            "scope": SCOPE,
            "key": key(device_id),
            "value": value.map(|v| serde_json::to_value(v).expect("a registration serializes")),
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
pub struct MemoryStore(Arc<Mutex<HashMap<String, Value>>>);

impl MemoryStore {
    pub fn raw(&self, device_id: &str) -> Option<Value> {
        self.0.lock().unwrap().get(&key(device_id)).cloned()
    }
}

#[async_trait]
impl Store for MemoryStore {
    async fn get(&self, device_id: &str) -> Result<Option<Stored>, StoreError> {
        Ok(self.raw(device_id).and_then(parse))
    }

    async fn list(&self) -> Result<Vec<Stored>, StoreError> {
        let mut values: Vec<(String, Value)> = self
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        values.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(values.into_iter().filter_map(|(_, v)| parse(v)).collect())
    }

    async fn compare_and_set(
        &self,
        device_id: &str,
        expected: Option<&Value>,
        value: Option<&Registration>,
    ) -> Result<bool, StoreError> {
        let mut map = self.0.lock().unwrap();
        let current = map.get(&key(device_id)).filter(|v| !v.is_null());
        if current != expected {
            return Ok(false);
        }
        match value {
            Some(value) => {
                map.insert(key(device_id), serde_json::to_value(value).unwrap());
            }
            None => {
                map.remove(&key(device_id));
            }
        }
        Ok(true)
    }
}
