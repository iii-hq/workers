//! `push-client::send` and `push-client::test`: encrypt one message per
//! active device (contract §10.2) and queue one `push-client::deliver` per
//! device on `push-client-deliveries`. The plaintext never reaches the
//! queue: each message holds only its device's ciphertext. Both functions
//! are `observable: false` (the payload is the plaintext).
//!
//! Each device's message gets a `message_id` (stable across retries, the
//! relay's `idempotency_key`) and the send's `seq`, which orders messages
//! for one notification.

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use serde_json::{Map, Value, json};

use crate::crypto::{self, CryptoError, DeviceKey};
use crate::devices::valid_device_id;
use crate::error::ClientError;
use crate::service::{MAX_DEVICES, NOW_OR_NEVER_MS, PushClient};
use crate::store::Device;
use crate::types::{DeliverRequest, DeviceState, Kind, SendRequest, SendResponse};

pub const MAX_TTL_S: u32 = 86_400;
const MAX_COLLAPSE_BYTES: usize = 256;
/// The collapse of `push-client::test`'s message.
pub const TEST_COLLAPSE: &str = "push-client-test";
const TEST_TTL_S: u32 = 600;

/// What `push-client::test` sends: a notification whose body is
/// "Notifications work".
/// `m1_` + 26 lowercase base32 (128 random bits).
pub fn message_id() -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut bytes = [0u8; 17];
    SystemRandom::new()
        .fill(&mut bytes[..16])
        .expect("the system random source works");
    let mut id = String::from("m1_");
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 && id.len() < 3 + 26 {
            bits -= 5;
            id.push(ALPHABET[((buffer >> bits) & 31) as usize] as char);
        }
    }
    id
}

pub fn test_payload() -> Map<String, Value> {
    json!({
        "test": true,
        "item": {"id": TEST_COLLAPSE, "kind": "test", "summary": "Notifications work", "count": 1},
    })
    .as_object()
    .cloned()
    .expect("an object")
}

impl PushClient {
    /// `push-client::send`.
    pub async fn send(&self, req: SendRequest) -> Result<SendResponse, ClientError> {
        if req.collapse.is_empty()
            || req.collapse.len() > MAX_COLLAPSE_BYTES
            || req.collapse.chars().any(char::is_control)
        {
            return Err(ClientError::Invalid(format!(
                "collapse must be 1-{MAX_COLLAPSE_BYTES} bytes, no control characters"
            )));
        }
        if req.ttl_s > MAX_TTL_S {
            return Err(ClientError::Invalid(format!("ttl_s must be 0-{MAX_TTL_S}")));
        }
        if let Some(devices) = &req.devices
            && (devices.len() > MAX_DEVICES || !devices.iter().all(|d| valid_device_id(d)))
        {
            return Err(ClientError::Invalid(format!(
                "devices must be at most {MAX_DEVICES} device ids"
            )));
        }
        crate::quick::check(&req.payload).map_err(ClientError::Invalid)?;
        let now = self.now_ms();
        let plaintext = crypto::plaintext(req.kind, now, &req.payload).map_err(|e| match e {
            CryptoError::TooLarge(_) => ClientError::TooLarge(e.to_string()),
            other => ClientError::Invalid(other.to_string()),
        })?;
        let expires_ms = if req.ttl_s == 0 {
            now + NOW_OR_NEVER_MS
        } else {
            now + i64::from(req.ttl_s) * 1000
        };
        let targets: Vec<_> = self
            .store
            .list()
            .await?
            .into_iter()
            .map(|stored| stored.record)
            .filter(|r| r.state == DeviceState::Active)
            .filter(|r| {
                req.devices
                    .as_ref()
                    .is_none_or(|ids| ids.contains(&r.device_id))
            })
            .collect();
        let seq = self.next_seq();
        let total = targets.len();
        let mut queued = 0u32;
        let mut failed: Vec<String> = Vec::new();
        let mut failure = None;
        for record in targets {
            let key = match DeviceKey::new(&record.kid, &record.key) {
                Ok(key) => key,
                Err(error) => {
                    tracing::warn!(device_id = %record.device_id, %error, "skipping a device whose key does not load");
                    continue;
                }
            };
            let collapse_id = key.collapse_id(&req.collapse);
            let envelope = key
                .seal(req.kind, &collapse_id, plaintext.as_bytes())
                .map_err(|e| ClientError::Invalid(e.to_string()))?;
            let delivery = DeliverRequest {
                message_id: message_id(),
                seq,
                attempt: 0,
                device_id: record.device_id.clone(),
                revision: record.revision,
                kind: req.kind,
                collapse_id,
                ttl_s: req.ttl_s,
                expires_ms,
                e: envelope,
                caller_worker_id: None,
            };
            match self.queue.enqueue(&delivery).await {
                Ok(()) => queued += 1,
                Err(error) => {
                    tracing::warn!(device_id = %record.device_id, %error, "could not queue a delivery");
                    failed.push(record.device_id.clone());
                    failure = Some(error);
                }
            }
        }
        // Never a silent partial send: the caller learns which devices got
        // nothing (the others are queued and stay queued).
        if let Some(error) = failure {
            return Err(ClientError::QueueUnavailable(format!(
                "queued {queued} of {total}; not queued for {}: {error}",
                failed.join(", ")
            )));
        }
        tracing::debug!(kind = req.kind.as_str(), queued, "send queued");
        Ok(SendResponse { queued })
    }

    /// `push-client::test`: "Notifications work" to one active device.
    pub async fn test(&self, device_id: &str) -> Result<SendResponse, ClientError> {
        if !valid_device_id(device_id) {
            return Err(ClientError::Invalid("device_id".into()));
        }
        match self.store.entry(device_id).await? {
            None => return Err(ClientError::DeviceUnknown),
            Some(Device::Corrupt { .. }) => return Err(ClientError::DeviceCorrupt),
            Some(Device::Valid(stored)) if stored.record.state != DeviceState::Active => {
                return Err(ClientError::DeviceDead);
            }
            Some(Device::Valid(_)) => {}
        }
        self.send(SendRequest {
            collapse: TEST_COLLAPSE.into(),
            kind: Kind::Alert,
            ttl_s: TEST_TTL_S,
            payload: test_payload(),
            devices: Some(vec![device_id.to_string()]),
            caller_worker_id: None,
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use serde_json::json;

    use super::*;
    use crate::crypto::{DeviceKey, collapse_id};
    use crate::devices::tests::{KEY, parts, request};

    fn send(payload: Value, kind: Kind) -> SendRequest {
        SendRequest {
            collapse: "ses_root_demo".into(),
            kind,
            ttl_s: 3600,
            payload: payload.as_object().cloned().unwrap(),
            devices: None,
            caller_worker_id: None,
        }
    }

    // Prevents: a payload that a device can't open, or one device's
    // collapse id or ciphertext reused for another.
    #[tokio::test]
    async fn each_active_device_gets_its_own_ciphertext() {
        let p = parts();
        p.client.register(request("dev-1")).await.unwrap();
        let mut other = request("dev-2");
        other.kid = "k1_otherdevice".into();
        other.key = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [9u8; 32]);
        p.client.register(other).await.unwrap();

        let payload = json!({"item": {"id": "ny_demo", "summary": "Run npm test", "count": 1}});
        let answer = p
            .client
            .send(send(payload.clone(), Kind::Alert))
            .await
            .unwrap();
        assert_eq!(answer.queued, 2);
        let queued = p.queue.take();
        assert_eq!(queued.len(), 2);
        let first = &queued[0];
        assert_eq!(first.device_id, "dev-1");
        assert_eq!(
            first.collapse_id,
            collapse_id("k1_testvector01", "ses_root_demo")
        );
        assert_eq!(first.expires_ms, 1_765_630_000_000 + 3_600_000);
        assert_ne!(queued[0].collapse_id, queued[1].collapse_id);
        let key = DeviceKey::new("k1_testvector01", KEY).unwrap();
        let opened = key.open(Kind::Alert, &first.collapse_id, &first.e).unwrap();
        let value: Value = serde_json::from_slice(&opened).unwrap();
        assert_eq!(value["item"], payload["item"]);
        assert_eq!(value["v"], 1);
        assert_eq!(value["kind"], "alert");
        assert_eq!(value["at_ms"], 1_765_630_000_000i64);
        // The queue message holds no credential and no plaintext.
        let message = serde_json::to_string(first).unwrap();
        for leak in ["ss1_", "h1_", KEY, "Run npm test"] {
            assert!(!message.contains(leak), "{leak} in {message}");
        }
        // One send, one sequence; each device's copy its own message id.
        assert_eq!(queued[0].seq, queued[1].seq);
        assert_ne!(queued[0].message_id, queued[1].message_id);
        assert!(queued[0].message_id.starts_with("m1_") && queued[0].message_id.len() == 29);
        p.client
            .send(send(json!({"item": {}}), Kind::Clear))
            .await
            .unwrap();
        assert!(
            p.queue.take()[0].seq > first.seq,
            "a later send sorts after"
        );
    }

    // Prevents: a lock-screen action that runs any call a worker put in the
    // payload (review item 7).
    #[tokio::test]
    async fn a_quick_call_outside_the_allowlist_is_refused() {
        let p = parts();
        p.client.register(request("dev-1")).await.unwrap();
        let bad = json!({"item": {}, "quick": {
            "allow": {"function_id": "shell::exec", "payload": {"cmd": "rm -rf /"}},
            "deny": {"function_id": "shell::exec", "payload": {}}}});
        assert!(matches!(
            p.client.send(send(bad, Kind::Alert)).await,
            Err(ClientError::Invalid(_))
        ));
        assert!(p.queue.take().is_empty());
    }

    // Prevents: a send that queued for some devices and not others answering
    // a plain success (review item 9).
    #[tokio::test]
    async fn a_partial_queue_failure_names_the_devices_left_out() {
        let p = parts();
        p.client.register(request("dev-1")).await.unwrap();
        p.client.register(request("dev-2")).await.unwrap();
        p.queue.fail_for.lock().unwrap().push("dev-2".into());
        let error = p
            .client
            .send(send(json!({"item": {}}), Kind::Alert))
            .await
            .unwrap_err();
        let ClientError::QueueUnavailable(detail) = error else {
            panic!("{error:?}");
        };
        assert!(
            detail.contains("queued 1 of 2") && detail.contains("dev-2"),
            "{detail}"
        );
        assert_eq!(p.queue.take().len(), 1);
    }

    #[tokio::test]
    async fn dead_and_unlisted_devices_get_nothing() {
        let p = parts();
        p.client.register(request("dev-1")).await.unwrap();
        p.client.register(request("dev-2")).await.unwrap();
        p.edit("dev-2", |raw| raw["state"] = json!("dead")).await;
        let answer = p
            .client
            .send(send(json!({"item": {}}), Kind::Update))
            .await
            .unwrap();
        assert_eq!(answer.queued, 1);
        let mut only = send(json!({"item": {}}), Kind::Clear);
        only.devices = Some(vec!["dev-9".into()]);
        assert_eq!(p.client.send(only).await.unwrap().queued, 0);
        assert_eq!(p.client.test("dev-2").await, Err(ClientError::DeviceDead));
        assert_eq!(
            p.client.test("dev-9").await,
            Err(ClientError::DeviceUnknown)
        );
    }

    #[tokio::test]
    async fn the_test_message_says_notifications_work() {
        let p = parts();
        p.client.register(request("dev-1")).await.unwrap();
        p.queue.take();
        assert_eq!(p.client.test("dev-1").await.unwrap().queued, 1);
        let queued = p.queue.take().remove(0);
        let key = DeviceKey::new("k1_testvector01", KEY).unwrap();
        let value: Value = serde_json::from_slice(
            &key.open(Kind::Alert, &queued.collapse_id, &queued.e)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(value["item"]["summary"], "Notifications work");
        assert_eq!(value["test"], true);
        assert_eq!(queued.ttl_s, 600);
    }

    #[tokio::test]
    async fn sends_are_checked_and_a_queue_outage_is_an_error() {
        let p = parts();
        p.client.register(request("dev-1")).await.unwrap();
        let mut bad = send(json!({}), Kind::Alert);
        bad.collapse = String::new();
        assert!(matches!(
            p.client.send(bad).await,
            Err(ClientError::Invalid(_))
        ));
        let mut bad = send(json!({}), Kind::Alert);
        bad.ttl_s = MAX_TTL_S + 1;
        assert!(matches!(
            p.client.send(bad).await,
            Err(ClientError::Invalid(_))
        ));
        let huge = send(json!({"item": {"id": "x".repeat(4000)}}), Kind::Alert);
        assert!(matches!(
            p.client.send(huge).await,
            Err(ClientError::TooLarge(_))
        ));

        let mut now_or_never = send(json!({}), Kind::Alert);
        now_or_never.ttl_s = 0;
        p.client.send(now_or_never).await.unwrap();
        assert_eq!(
            p.queue.take()[0].expires_ms,
            1_765_630_000_000 + NOW_OR_NEVER_MS
        );

        p.queue.fail.store(true, Ordering::SeqCst);
        assert!(matches!(
            p.client.send(send(json!({}), Kind::Alert)).await,
            Err(ClientError::QueueUnavailable(_))
        ));
    }
}
