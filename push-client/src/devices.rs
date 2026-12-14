//! `push-client::devices::*`: the devices this engine notifies, as the app
//! registered them (contract §10.8). A registration holds the relay, the
//! device's handle, the sender the app made for this engine and its secret,
//! and the key the app made for this engine; only `list` leaves this worker,
//! without any of them.

use crate::config::relay_base;
use crate::crypto::DeviceKey;
use crate::error::ClientError;
use crate::service::{DEAD_KEPT_MS, MAX_DEVICES, PushClient};
use crate::store::{Device, Registration};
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

/// Equal in constant time (secrets).
fn same_secret(a: &str, b: &str) -> bool {
    aws_lc_rs::constant_time::verify_slices_are_equal(a.as_bytes(), b.as_bytes()).is_ok()
}

impl PushClient {
    /// `push-client::devices::register`: add the device, or replace its
    /// registration. The same registration again changes nothing.
    ///
    /// Replacing an active registration needs the sender secret it holds
    /// (`current_sender_secret`, or `sender_secret` itself when the sender is
    /// unchanged): a worker that can call this cannot re-point someone
    /// else's device. A new device id needs nothing (a worker on the engine
    /// can add its own device; it can read the harness anyway). A dead or
    /// unreadable registration may be replaced. At most [`MAX_DEVICES`]
    /// active devices.
    pub async fn register(&self, req: RegisterRequest) -> Result<RegisterResponse, ClientError> {
        let relay_url = check(self, &req)?;
        for _ in 0..CAS_ATTEMPTS {
            let current = self.store.entry(&req.device_id).await?;
            let old = match &current {
                Some(Device::Valid(stored)) => Some(&stored.record),
                _ => None,
            };
            if let Some(old) = old.filter(|old| old.state == DeviceState::Active) {
                let proof = req
                    .current_sender_secret
                    .as_deref()
                    .unwrap_or(&req.sender_secret);
                if !same_secret(proof, &old.sender_secret) {
                    tracing::warn!(device_id = %req.device_id, "refused to replace an active registration without its sender secret");
                    return Err(ClientError::NotAuthorized);
                }
            }
            let becomes_active = !current.as_ref().is_some_and(Device::is_active);
            if becomes_active {
                let active = self
                    .store
                    .entries()
                    .await?
                    .iter()
                    .filter(|d| d.is_active())
                    .count();
                if active >= MAX_DEVICES {
                    return Err(ClientError::TooManyDevices);
                }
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
                revision: self.next_revision(old.map(|o| o.revision)),
            };
            if let Some(old) = old {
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
                    current.as_ref().map(Device::raw),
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

    /// `push-client::devices::list`: every device, by id, with no secret;
    /// an unreadable registration as `state: corrupt`.
    pub async fn list(&self) -> Result<ListResponse, ClientError> {
        let mut devices: Vec<_> = self
            .store
            .entries()
            .await?
            .iter()
            .map(Device::info)
            .collect();
        devices.sort_by(|a, b| a.device_id.cmp(&b.device_id));
        Ok(ListResponse { devices })
    }

    /// `push-client::devices::remove`. Idempotent; deletes an unreadable
    /// registration too.
    pub async fn remove(&self, device_id: &str) -> Result<RemoveResponse, ClientError> {
        if !valid_device_id(device_id) {
            return Err(ClientError::Invalid("device_id".into()));
        }
        for _ in 0..CAS_ATTEMPTS {
            let Some(current) = self.store.entry(device_id).await? else {
                return Ok(RemoveResponse { removed: false });
            };
            if self
                .store
                .compare_and_set(device_id, Some(current.raw()), None)
                .await?
            {
                tracing::info!(device_id, "device removed");
                let previous = match &current {
                    Device::Valid(stored) => Some(stored.record.revision),
                    Device::Corrupt { .. } => None,
                };
                self.events.device_changed(DeviceChangedEvent {
                    device_id: device_id.to_string(),
                    revision: self.next_revision(previous),
                });
                return Ok(RemoveResponse { removed: true });
            }
        }
        Err(ClientError::Conflict)
    }

    /// Remove devices dead for longer than [`DEAD_KEPT_MS`]. Returns how
    /// many went.
    pub async fn sweep_dead(&self) -> Result<usize, ClientError> {
        let cutoff = self.now_ms() - DEAD_KEPT_MS;
        let mut removed = 0;
        for stored in self.store.list().await? {
            let record = &stored.record;
            if record.state != DeviceState::Dead || record.dead_ms.unwrap_or(i64::MAX) > cutoff {
                continue;
            }
            if self
                .store
                .compare_and_set(&record.device_id, Some(&stored.raw), None)
                .await?
            {
                tracing::info!(device_id = %record.device_id, "removed a device dead for 30 days");
                self.events.device_changed(DeviceChangedEvent {
                    device_id: record.device_id.clone(),
                    revision: self.next_revision(Some(record.revision)),
                });
                removed += 1;
            }
        }
        Ok(removed)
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
    use crate::store::{MemoryKv, Store};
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
        pub store: MemoryKv,
        pub queue: Arc<RecordingQueue>,
        pub events: Arc<RecordingEvents>,
        pub now: Arc<AtomicI64>,
    }

    pub fn parts_with(relay: Arc<dyn Relay>, hosts: &[&str]) -> Parts {
        let store = MemoryKv::default();
        let queue = Arc::new(RecordingQueue::default());
        let events = Arc::new(RecordingEvents::default());
        let now = Arc::new(AtomicI64::new(1_765_630_000_000));
        let clock_now = now.clone();
        let client = PushClient::new(
            PushClientConfig {
                allowed_relay_hosts: hosts.iter().map(|h| h.to_string()).collect(),
                ..PushClientConfig::default()
            },
            Store::new(Arc::new(store.clone())),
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

    impl Parts {
        /// Overwrite a device's stored record with `edit` applied.
        pub async fn edit(&self, device_id: &str, edit: impl FnOnce(&mut Value)) {
            let current = self.store.raw(device_id).unwrap();
            let mut raw = current.clone();
            edit(&mut raw);
            let record: Registration = serde_json::from_value(raw).unwrap();
            assert!(
                self.client
                    .store
                    .compare_and_set(device_id, Some(&current), Some(&record))
                    .await
                    .unwrap()
            );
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
        assert_eq!(list.devices[0].platform, Some(Platform::Android));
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
        replaced.sender_secret = format!("ss1_{}", "d".repeat(52));
        replaced.current_sender_secret = Some(format!("ss1_{}", "c".repeat(52)));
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
        p.edit("dev-1", |raw| {
            raw["state"] = "dead".into();
            raw["dead_reason"] = "handle_unknown".into();
        })
        .await;
        // A dead device needs no secret: the app heals it with a new sender.
        let mut healed = request("dev-1");
        healed.sender_id = format!("s1_{}", "e".repeat(16));
        healed.sender_secret = format!("ss1_{}", "e".repeat(52));
        let back = p.client.register(healed).await.unwrap();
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
        // Only active devices count (review item 14).
        p.edit("dev-1", |raw| raw["state"] = "dead".into()).await;
        assert!(p.client.register(request("one-more")).await.is_ok());
        assert_eq!(
            p.client.register(request("dev-1")).await,
            Err(ClientError::TooManyDevices),
            "a dead one coming back would make 65 active"
        );
    }

    // Prevents: any worker on the engine re-pointing someone's device at
    // its own sender or key (review item 2).
    #[tokio::test]
    async fn replacing_an_active_registration_needs_its_sender_secret() {
        let p = parts();
        p.client.register(request("dev-1")).await.unwrap();
        let mut hijack = request("dev-1");
        hijack.sender_id = format!("s1_{}", "x".repeat(16));
        hijack.sender_secret = format!("ss1_{}", "x".repeat(52));
        assert_eq!(
            p.client.register(hijack.clone()).await,
            Err(ClientError::NotAuthorized)
        );
        hijack.current_sender_secret = Some(format!("ss1_{}", "y".repeat(52)));
        assert_eq!(
            p.client.register(hijack.clone()).await,
            Err(ClientError::NotAuthorized)
        );
        assert_eq!(
            p.store.raw("dev-1").unwrap()["sender_id"],
            format!("s1_{}", "b".repeat(16))
        );
        hijack.current_sender_secret = Some(format!("ss1_{}", "c".repeat(52)));
        assert!(p.client.register(hijack).await.is_ok());
        // The same sender proves itself: a new key or label needs nothing else.
        let mut rekey = request("dev-1");
        rekey.sender_id = format!("s1_{}", "x".repeat(16));
        rekey.sender_secret = format!("ss1_{}", "x".repeat(52));
        rekey.kid = "k1_rotated".into();
        assert!(p.client.register(rekey).await.is_ok());
        // A new device id is open.
        assert!(p.client.register(request("dev-2")).await.is_ok());
    }

    // Prevents: an unreadable registration that can be neither seen, removed
    // nor replaced (review item 13).
    #[tokio::test]
    async fn a_corrupt_registration_is_listed_removed_and_overwritten() {
        let p = parts();
        let corrupt = serde_json::json!({"device_id": "dev-9", "platform": "nokia", "sender_secret": "ss1_old"});
        p.store.put_raw(
            crate::store::SCOPE,
            &crate::store::key("dev-9"),
            corrupt.clone(),
        );
        let list = p.client.list().await.unwrap();
        assert_eq!(list.devices[0].state, DeviceState::Corrupt);
        assert_eq!(list.devices[0].platform, None);
        assert!(!serde_json::to_string(&list).unwrap().contains("ss1_old"));
        assert_eq!(
            p.client.test("dev-9").await,
            Err(ClientError::DeviceCorrupt)
        );
        assert!(
            p.client.register(request("dev-9")).await.is_ok(),
            "no secret needed"
        );
        assert_eq!(
            p.client.list().await.unwrap().devices[0].state,
            DeviceState::Active
        );
        p.store
            .put_raw(crate::store::SCOPE, &crate::store::key("dev-9"), corrupt);
        assert!(p.client.remove("dev-9").await.unwrap().removed);
        assert!(p.client.list().await.unwrap().devices.is_empty());
    }

    // Prevents: dead devices piling up forever (review item 14).
    #[tokio::test]
    async fn devices_dead_for_thirty_days_are_swept() {
        let p = parts();
        let now = p.now.load(Ordering::SeqCst);
        for (id, dead_ms) in [("old", now - DEAD_KEPT_MS - 1), ("recent", now - 1_000)] {
            p.client.register(request(id)).await.unwrap();
            p.edit(id, |raw| {
                raw["state"] = "dead".into();
                raw["dead_ms"] = dead_ms.into();
            })
            .await;
        }
        p.client.register(request("alive")).await.unwrap();
        assert_eq!(p.client.sweep_dead().await.unwrap(), 1);
        let ids: Vec<String> = p
            .client
            .list()
            .await
            .unwrap()
            .devices
            .into_iter()
            .map(|d| d.device_id)
            .collect();
        assert_eq!(ids, ["alive", "recent"]);
    }
}
