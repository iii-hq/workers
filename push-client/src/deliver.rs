//! `push-client::deliver`: the queue's target. It reads the device's
//! registration, posts the ciphertext to `<relay>/v1/send` with the sender
//! secret as the bearer, and acts on the answer (contract §10.4):
//!
//! | Relay answers | Delivery | Device |
//! |---|---|---|
//! | `2xx` (`202 {delivery_id}`) | `sent` | `last_ok_ms` |
//! | `400` (`invalid`, `too_large`) | `dropped`, the code logged | — |
//! | `401` | `dead` | dead, `sender_revoked` |
//! | `404` | `dead` | dead, `handle_unknown` |
//! | `410` | `dead` | dead, `token_dead` |
//! | `429` or `503` with `Retry-After` | waits it out (up to 30 s per attempt), then the queue retries; `expired` once past its TTL | — |
//! | `503` without, other `5xx`, no answer | the queue retries (backoff), then its dead-letter queue | — |
//! | any other `4xx` | `dropped` | — |
//!
//! A `429` is never a drop: a fresh device's small daily budget at the relay
//! or a sender's limit only delays the message, up to its TTL.
//!
//! A message whose device was removed, registered again or marked dead
//! since it was queued is `superseded`: its key, sender or relay may be
//! gone. A relay host the configuration no longer allows is `dropped`.

use std::time::Duration;

use serde_json::{Value, json};

use crate::config::{relay_base, send_url};
use crate::error::ClientError;
use crate::service::PushClient;
use crate::store::Stored;
use crate::types::{
    DeadReason, DeliverRequest, DeliverResponse, DeliveryState, DeviceChangedEvent, DeviceState,
};

const CAS_ATTEMPTS: usize = 8;

fn done(state: DeliveryState, status: u16, code: Option<&str>) -> DeliverResponse {
    DeliverResponse {
        state,
        status,
        code: code.map(str::to_owned),
        delivery_id: None,
    }
}

impl PushClient {
    /// The seconds a message has left, for the relay's `ttl_s`: at least 1,
    /// at most what it was sent with (`0` stays "now or never").
    fn ttl_left(&self, req: &DeliverRequest) -> u32 {
        if req.ttl_s == 0 {
            return 0;
        }
        let left_ms = (req.expires_ms - self.now_ms()).max(0);
        let left_s = u32::try_from((left_ms + 999) / 1000).unwrap_or(u32::MAX);
        left_s.clamp(1, req.ttl_s)
    }

    /// `push-client::deliver`. An error asks the queue to try again later.
    pub async fn deliver(&self, req: DeliverRequest) -> Result<DeliverResponse, ClientError> {
        let Some(stored) = self.store.get(&req.device_id).await? else {
            return Ok(done(DeliveryState::Superseded, 0, Some("removed")));
        };
        let record = &stored.record;
        if record.state == DeviceState::Dead {
            return Ok(done(DeliveryState::Superseded, 0, Some("dead")));
        }
        if record.revision != req.revision || record.kid != req.e.kid {
            return Ok(done(DeliveryState::Superseded, 0, Some("registered_again")));
        }
        let base = match relay_base(&self.config(), &record.relay_url) {
            Ok(base) => base,
            Err(_) => {
                tracing::warn!(device_id = %req.device_id, "the device's relay is no longer allowed; dropping its delivery");
                return Ok(done(DeliveryState::Dropped, 0, Some("relay_not_allowed")));
            }
        };
        let url = send_url(&base);
        let mut waited = Duration::ZERO;
        loop {
            if self.now_ms() >= req.expires_ms {
                return Ok(done(DeliveryState::Expired, 0, None));
            }
            let body = json!({
                "handle": record.handle,
                "sender_id": record.sender_id,
                "kind": req.kind,
                "collapse_id": req.collapse_id,
                "ttl_s": self.ttl_left(&req),
                "e": req.e,
            });
            let answer = match self
                .relay
                .post(&url, &record.sender_secret, &body, self.request_timeout())
                .await
            {
                Ok(answer) => answer,
                Err(error) => {
                    tracing::warn!(device_id = %req.device_id, reason = error.0, "the relay did not answer; the queue retries");
                    return Err(ClientError::Retry(format!(
                        "relay unreachable ({})",
                        error.0
                    )));
                }
            };
            let code = answer.code();
            let status = answer.status;
            match status {
                200..=299 => {
                    self.mark_ok(&stored).await;
                    tracing::info!(device_id = %req.device_id, kind = req.kind.as_str(), "delivered to the relay");
                    return Ok(DeliverResponse {
                        state: DeliveryState::Sent,
                        status,
                        code: None,
                        delivery_id: answer
                            .body
                            .get("delivery_id")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    });
                }
                400 => {
                    tracing::warn!(device_id = %req.device_id, code = code.as_deref().unwrap_or("-"), "the relay refused the message; dropped");
                    return Ok(done(DeliveryState::Dropped, status, code.as_deref()));
                }
                401 | 404 | 410 => {
                    let reason = match status {
                        401 => DeadReason::SenderRevoked,
                        404 => DeadReason::HandleUnknown,
                        _ => DeadReason::TokenDead,
                    };
                    self.mark_dead(&req, reason).await?;
                    return Ok(done(DeliveryState::Dead, status, code.as_deref()));
                }
                429 | 503 => {
                    let Some(retry_after) = answer.retry_after_s else {
                        tracing::info!(device_id = %req.device_id, status, "the relay is busy; the queue retries");
                        return Err(ClientError::Retry(format!(
                            "relay answered {status} {}",
                            code.as_deref().unwrap_or("")
                        )));
                    };
                    let wait = Duration::from_secs(retry_after.max(1));
                    let until_ms = self.now_ms() + wait.as_millis() as i64;
                    if until_ms >= req.expires_ms {
                        tracing::info!(device_id = %req.device_id, status, retry_after, "the relay asks to wait past the message's TTL; expired");
                        return Ok(done(DeliveryState::Expired, status, code.as_deref()));
                    }
                    if waited + wait > self.max_job_wait {
                        return Err(ClientError::Retry(format!(
                            "relay answered {status}, retry after {retry_after} s"
                        )));
                    }
                    waited += wait;
                    tokio::time::sleep(wait).await;
                }
                500..=599 => {
                    return Err(ClientError::Retry(format!("relay answered {status}")));
                }
                _ => {
                    tracing::warn!(device_id = %req.device_id, status, "unexpected relay answer; dropped");
                    return Ok(done(DeliveryState::Dropped, status, code.as_deref()));
                }
            }
        }
    }

    /// Record the relay's acceptance (best effort, no revision change).
    async fn mark_ok(&self, stored: &Stored) {
        let mut record = stored.record.clone();
        record.last_ok_ms = Some(self.now_ms());
        if let Err(error) = self
            .store
            .compare_and_set(&record.device_id, Some(&stored.raw), Some(&record))
            .await
        {
            tracing::debug!(%error, "could not record the delivery time");
        }
    }

    /// Mark the device dead, unless it was registered again since `req` was
    /// queued (the new registration is not the one the relay refused).
    async fn mark_dead(&self, req: &DeliverRequest, reason: DeadReason) -> Result<(), ClientError> {
        for _ in 0..CAS_ATTEMPTS {
            let Some(current) = self.store.get(&req.device_id).await? else {
                return Ok(());
            };
            let record = &current.record;
            if record.revision != req.revision || record.state == DeviceState::Dead {
                return Ok(());
            }
            let now = self.now_ms();
            let mut dead = record.clone();
            dead.state = DeviceState::Dead;
            dead.dead_reason = Some(reason);
            dead.dead_ms = Some(now);
            dead.updated_ms = now;
            dead.revision = self.next_revision(Some(record.revision));
            if self
                .store
                .compare_and_set(&req.device_id, Some(&current.raw), Some(&dead))
                .await?
            {
                tracing::warn!(device_id = %req.device_id, reason = reason.as_str(), "device marked dead");
                self.events.device_changed(DeviceChangedEvent {
                    device_id: dead.device_id.clone(),
                    revision: dead.revision,
                });
                return Ok(());
            }
        }
        Err(ClientError::Conflict)
    }
}
