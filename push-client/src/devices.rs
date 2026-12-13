//! `push-client::devices::*`: the devices this engine notifies, as the app
//! registered them (contract §10.8). A registration holds the relay, the
//! device's handle, the sender the app made for this engine and its secret,
//! and the key the app made for this engine; only `list` leaves this worker,
//! without any of them.

use crate::config::relay_base;
use crate::crypto::DeviceKey;
use crate::error::ClientError;
use crate::service::{MAX_DEVICES, PushClient};
use crate::store::Registration;
use crate::types::{
    DeviceChangedEvent, DeviceState, ListResponse, RegisterRequest, RegisterResponse,
    RemoveResponse,
};

/// How many times a write is tried again when the registration changed
/// under it.
const CAS_ATTEMPTS: usize = 8;
const MAX_LABEL_CHARS: usize = 120;

/// 1-128 of `A-Z a-z 0-9 . _ : -`.
pub fn valid_device_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// `<prefix>` + exactly `chars` of lowercase base32 (the relay's ids).
fn relay_id(value: &str, prefix: &str, chars: usize) -> bool {
    value.strip_prefix(prefix).is_some_and(|rest| {
        rest.len() == chars
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
    })
}

/// A registration request, checked; the relay's base URL normalized.
fn check(client: &PushClient, req: &RegisterRequest) -> Result<String, ClientError> {
    if !valid_device_id(&req.device_id) {
        return Err(ClientError::Invalid(
            "device_id must be 1-128 of A-Z a-z 0-9 . _ : -".into(),
        ));
    }
    let label = req.label.trim();
    if label.is_empty()
        || label.chars().count() > MAX_LABEL_CHARS
        || label.chars().any(char::is_control)
    {
        return Err(ClientError::Invalid(format!(
            "label must be 1-{MAX_LABEL_CHARS} characters, no control characters"
        )));
    }
    if !relay_id(&req.handle, "h1_", 26) {
        return Err(ClientError::Invalid(
            "handle must be h1_ and 26 base32".into(),
        ));
    }
    if !relay_id(&req.sender_id, "s1_", 16) {
        return Err(ClientError::Invalid(
            "sender_id must be s1_ and 16 base32".into(),
        ));
    }
    if !relay_id(&req.sender_secret, "ss1_", 52) {
        return Err(ClientError::Invalid(
            "sender_secret must be ss1_ and 52 base32".into(),
        ));
    }
    DeviceKey::new(&req.kid, &req.key).map_err(|e| ClientError::Invalid(e.to_string()))?;
    let base =
        relay_base(&client.config(), &req.relay_url).map_err(ClientError::RelayNotAllowed)?;
    Ok(base.as_str().trim_end_matches('/').to_string())
}

impl PushClient {
    /// `push-client::devices::register`: add the device, or replace its
    /// registration. The same registration again changes nothing.
    pub async fn register(&self, req: RegisterRequest) -> Result<RegisterResponse, ClientError> {
        let relay_url = check(self, &req)?;
        for _ in 0..CAS_ATTEMPTS {
            let current = self.store.get(&req.device_id).await?;
            if current.is_none() && self.store.list().await?.len() >= MAX_DEVICES {
                return Err(ClientError::TooManyDevices);
            }
            let now = self.now_ms();
            let mut record = Registration {
                device_id: req.device_id.clone(),
                label: req.label.trim().to_string(),
                platform: req.platform,
                relay_url: relay_url.clone(),
                handle: req.handle.clone(),
                sender_id: req.sender_id.clone(),
                sender_secret: req.sender_secret.clone(),
                kid: req.kid.clone(),
                key: req.key.trim().to_string(),
                state: DeviceState::Active,
                dead_reason: None,
                dead_ms: None,
                last_ok_ms: None,
                created_ms: now,
                updated_ms: now,
                revision: self.next_revision(current.as_ref().map(|c| c.record.revision)),
            };
            if let Some(current) = &current {
                let old = &current.record;
                if old.same_target(&record) {
                    if old.state == DeviceState::Active
                        && old.label == record.label
                        && old.platform == record.platform
                    {
                        return Ok(RegisterResponse {
                            device_id: old.device_id.clone(),
                            revision: old.revision,
                        });
                    }
                    record.last_ok_ms = old.last_ok_ms;
                }
                record.created_ms = old.created_ms;
            }
            if self
                .store
                .compare_and_set(
                    &req.device_id,
                    current.as_ref().map(|c| &c.raw),
                    Some(&record),
                )
                .await?
            {
                tracing::info!(
                    device_id = %record.device_id,
                    platform = ?record.platform,
                    revision = record.revision,
                    replaced = current.is_some(),
                    "device registered"
                );
                self.events.device_changed(DeviceChangedEvent {
                    device_id: record.device_id.clone(),
                    revision: record.revision,
                });
                return Ok(RegisterResponse {
                    device_id: record.device_id,
                    revision: record.revision,
                });
            }
        }
        Err(ClientError::Conflict)
    }

    /// `push-client::devices::list`: every device, by id, with no secret.
    pub async fn list(&self) -> Result<ListResponse, ClientError> {
        let mut devices: Vec<_> = self
            .store
            .list()
            .await?
            .into_iter()
            .map(|stored| stored.record.info())
            .collect();
        devices.sort_by(|a, b| a.device_id.cmp(&b.device_id));
        Ok(ListResponse { devices })
    }

    /// `push-client::devices::remove`. Idempotent.
    pub async fn remove(&self, device_id: &str) -> Result<RemoveResponse, ClientError> {
        if !valid_device_id(device_id) {
            return Err(ClientError::Invalid("device_id".into()));
        }
        for _ in 0..CAS_ATTEMPTS {
            let Some(current) = self.store.get(device_id).await? else {
                return Ok(RemoveResponse { removed: false });
            };
            if self
                .store
                .compare_and_set(device_id, Some(&current.raw), None)
                .await?
            {
                tracing::info!(device_id, "device removed");
                self.events.device_changed(DeviceChangedEvent {
                    device_id: device_id.to_string(),
                    revision: self.next_revision(Some(current.record.revision)),
                });
                return Ok(RemoveResponse { removed: true });
            }
        }
        Err(ClientError::Conflict)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    use async_trait::async_trait;
    use serde_json::Value;

    use super::*;
    use crate::config::PushClientConfig;
    use crate::relay::{Relay, RelayAnswer, TransportError};
    use crate::service::{RecordingEvents, RecordingQueue};
    use crate::store::{MemoryStore, Store};
    use crate::types::Platform;

    pub const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

    pub struct NoRelay;

    #[async_trait]
    impl Relay for NoRelay {
        async fn post(
            &self,
            _: &reqwest::Url,
            _: &str,
            _: &Value,
            _: std::time::Duration,
        ) -> Result<RelayAnswer, TransportError> {
            Err(TransportError("ConnectionFailed"))
        }
    }

    pub struct Parts {
        pub client: PushClient,
        pub store: MemoryStore,
        pub queue: Arc<RecordingQueue>,
        pub events: Arc<RecordingEvents>,
        pub now: Arc<AtomicI64>,
    }

    pub fn parts_with(relay: Arc<dyn Relay>, hosts: &[&str]) -> Parts {
        let store = MemoryStore::default();
        let queue = Arc::new(RecordingQueue::default());
        let events = Arc::new(RecordingEvents::default());
        let now = Arc::new(AtomicI64::new(1_765_630_000_000));
        let clock_now = now.clone();
        let client = PushClient::new(
            PushClientConfig {
                allowed_relay_hosts: hosts.iter().map(|h| h.to_string()).collect(),
                ..PushClientConfig::default()
            },
            Arc::new(store.clone()),
            relay,
            queue.clone(),
            events.clone(),
            Arc::new(move || clock_now.load(Ordering::SeqCst)),
        );
        Parts {
            client,
            store,
            queue,
            events,
            now,
        }
    }

    pub fn parts() -> Parts {
        parts_with(Arc::new(NoRelay), &["push.iii.dev"])
    }

    pub fn request(device_id: &str) -> RegisterRequest {
        serde_json::from_value(serde_json::json!({
            "device_id": device_id,
            "label": "Pixel 9 · 3f2a",
            "platform": "android",
            "relay_url": "https://push.iii.dev",
            "handle": format!("h1_{}", "a".repeat(26)),
            "sender_id": format!("s1_{}", "b".repeat(16)),
            "sender_secret": format!("ss1_{}", "c".repeat(52)),
            "kid": "k1_testvector01",
            "key": KEY,
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn a_device_registers_lists_without_secrets_and_is_removed() {
        let p = parts();
        let response = p.client.register(request("dev-1")).await.unwrap();
        assert_eq!(response.device_id, "dev-1");
        assert_eq!(response.revision, 1_765_630_000_000);
        let list = p.client.list().await.unwrap();
        assert_eq!(list.devices.len(), 1);
        let shown = serde_json::to_string(&list).unwrap();
        for secret in ["ss1_", KEY, "h1_", "push.iii.dev"] {
            assert!(
                !shown.contains(secret),
                "{secret} leaked into list: {shown}"
            );
        }
        assert_eq!(list.devices[0].platform, Platform::Android);
        assert_eq!(list.devices[0].state, DeviceState::Active);

        assert!(p.client.remove("dev-1").await.unwrap().removed);
        assert!(!p.client.remove("dev-1").await.unwrap().removed);
        assert!(p.client.list().await.unwrap().devices.is_empty());
        let events = p.events.events();
        assert_eq!(events.len(), 2);
        assert!(events[1].revision > events[0].revision);
    }

    // Prevents: an app that registers again (a new sender after a relay
    // 404, a new key) ending with two registrations for one device, or a
    // repeat of the same registration counting as a change (§10.8).
    #[tokio::test]
    async fn a_new_registration_replaces_the_old_one_and_a_repeat_changes_nothing() {
        let p = parts();
        let first = p.client.register(request("dev-1")).await.unwrap();
        let again = p.client.register(request("dev-1")).await.unwrap();
        assert_eq!(first, again);
        assert_eq!(p.events.events().len(), 1);

        let mut replaced = request("dev-1");
        replaced.sender_id = format!("s1_{}", "d".repeat(16));
        p.now.fetch_add(5, Ordering::SeqCst);
        let second = p.client.register(replaced).await.unwrap();
        assert!(second.revision > first.revision);
        assert_eq!(p.client.list().await.unwrap().devices.len(), 1);
        let stored = p.store.raw("dev-1").unwrap();
        assert_eq!(stored["sender_id"], format!("s1_{}", "d".repeat(16)));
        assert_eq!(p.events.events().len(), 2);
    }

    #[tokio::test]
    async fn a_dead_device_comes_back_when_registered_again() {
        let p = parts();
        p.client.register(request("dev-1")).await.unwrap();
        let mut raw = p.store.raw("dev-1").unwrap();
        raw["state"] = "dead".into();
        raw["dead_reason"] = "handle_unknown".into();
        let record: Registration = serde_json::from_value(raw.clone()).unwrap();
        let current = p.store.raw("dev-1").unwrap();
        assert!(
            p.store
                .compare_and_set("dev-1", Some(&current), Some(&record))
                .await
                .unwrap()
        );
        let back = p.client.register(request("dev-1")).await.unwrap();
        let list = p.client.list().await.unwrap();
        assert_eq!(list.devices[0].state, DeviceState::Active);
        assert_eq!(list.devices[0].dead_reason, None);
        assert_eq!(list.devices[0].revision, back.revision);
    }

    // Prevents: a client pointing this engine's sender secrets at a host of
    // its choosing, or registrations the relay would refuse anyway.
    #[tokio::test]
    async fn registrations_are_checked() {
        let p = parts();
        let mut bad = request("dev-1");
        bad.relay_url = "https://evil.example".into();
        assert!(matches!(
            p.client.register(bad).await,
            Err(ClientError::RelayNotAllowed(_))
        ));
        type Edit = fn(&mut RegisterRequest);
        let edits: [(&str, Edit); 8] = [
            ("device_id", |r| r.device_id = "a b".into()),
            ("label", |r| r.label = " ".into()),
            ("label", |r| r.label = "x\ny".into()),
            ("handle", |r| r.handle = "h1_short".into()),
            ("sender_id", |r| {
                r.sender_id = format!("s1_{}", "B".repeat(16))
            }),
            ("sender_secret", |r| r.sender_secret = "ss1_x".into()),
            ("kid", |r| r.kid = "kid".into()),
            ("key", |r| r.key = "AAEC".into()),
        ];
        for (field, edit) in edits {
            let mut req = request("dev-1");
            edit(&mut req);
            assert!(
                matches!(p.client.register(req).await, Err(ClientError::Invalid(_))),
                "{field}"
            );
        }
        assert!(p.client.list().await.unwrap().devices.is_empty());
        // Debug prints no credential.
        let debug = format!("{:?}", request("dev-1"));
        assert!(!debug.contains("ss1_") && !debug.contains(KEY), "{debug}");
    }

    #[tokio::test]
    async fn an_engine_keeps_at_most_max_devices() {
        let p = parts();
        for i in 0..MAX_DEVICES {
            p.client
                .register(request(&format!("dev-{i}")))
                .await
                .unwrap();
        }
        assert_eq!(
            p.client.register(request("one-more")).await,
            Err(ClientError::TooManyDevices)
        );
        // A known device can still register again.
        let mut again = request("dev-0");
        again.label = "Renamed".into();
        assert!(p.client.register(again).await.is_ok());
    }
}
