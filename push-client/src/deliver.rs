//! `push-client::deliver`: the queue's target. It reads the device's
//! registration, posts the ciphertext to `<relay>/v1/send` with the sender
//! secret as the bearer, and acts on the answer (contract §10.4):
//!
//! | Relay answers | Delivery | Device |
//! |---|---|---|
//! | `2xx` (`202 {delivery_id}`) | `sent` | `last_ok_ms` |
//! | `400` (`invalid`, `too_large`) | `dropped`, the code logged | — |
//! | `401` | `dead` | dead, `sender_revoked` |
//! | `404` `handle_unknown` | `dead` | dead, `handle_unknown` |
//! | any other `404` (a wrong relay URL) | `requeued` with backoff, logged | kept |
//! | `410` | `dead` | dead, `token_dead` |
//! | `429` or `503` with `Retry-After` | waits inline when it is at most 1 s, else `requeued` after it | — |
//! | `503` without, other `5xx`, no answer | `requeued` with backoff (2 s doubling, at most 5 min) | — |
//! | any other `4xx` | `dropped` | — |
//!
//! A message is never dropped for a rate limit or an outage: it waits in
//! the delayed set (state, swept every 5 s) and goes back on the queue when
//! due, until its TTL passes; then it is `expired`, logged and counted. A
//! `429` on a fresh device's small daily budget only delays it.
//!
//! Order: each (device, collapse id) keeps the newest `seq` taken for
//! posting; an older message is `superseded`, so a delayed alert never
//! lands after its clear. A message whose device was removed, registered
//! again or marked dead since it was queued is `superseded` too; one whose
//! relay host the configuration no longer allows is `dropped`.
//!
//! Every message carries `idempotency_key` (its `message_id`) so a relay
//! that dedupes per sender drops a retried copy. A relay that refuses the
//! field (`400 invalid` naming it, relays before it) gets the message again
//! without it, and every later one.

use std::time::Duration;

use serde_json::{Value, json};

use crate::config::{relay_base, send_url};
use crate::error::ClientError;
use crate::service::{BACKOFF_MAX_MS, BACKOFF_MIN_MS, Counters, POSTED_KEPT_MS, PushClient};
use crate::store::{Delayed, Posted, Stored};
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

/// The wait before attempt `attempt + 1`: 2 s, doubling, at most 5 min.
pub fn backoff_ms(attempt: u32) -> i64 {
    BACKOFF_MIN_MS
        .saturating_mul(1i64 << attempt.min(20))
        .min(BACKOFF_MAX_MS)
}

/// A `400` that refuses the `idempotency_key` field itself.
fn refuses_idempotency_key(code: Option<&str>, body: &Value) -> bool {
    code == Some("invalid")
        && body
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(|m| m.contains("idempotency_key"))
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

    fn superseded(&self, code: &str) -> DeliverResponse {
        Counters::bump(&self.counters.superseded);
        done(DeliveryState::Superseded, 0, Some(code))
    }

    fn dropped(&self, req: &DeliverRequest, status: u16, code: Option<&str>) -> DeliverResponse {
        let total = Counters::bump(&self.counters.dropped);
        tracing::warn!(
            device_id = %req.device_id,
            status,
            code = code.unwrap_or("-"),
            dropped_total = total,
            "delivery dropped"
        );
        done(DeliveryState::Dropped, status, code)
    }

    fn expired(&self, req: &DeliverRequest, status: u16, code: Option<&str>) -> DeliverResponse {
        let total = Counters::bump(&self.counters.expired);
        tracing::warn!(
            device_id = %req.device_id,
            kind = req.kind.as_str(),
            attempt = req.attempt,
            expired_total = total,
            "delivery expired before the relay took it"
        );
        done(DeliveryState::Expired, status, code)
    }

    /// `push-client::deliver`. An error asks the queue to try again (only
    /// when this worker's own state or queue failed).
    pub async fn deliver(&self, req: DeliverRequest) -> Result<DeliverResponse, ClientError> {
        let Some(stored) = self.store.get(&req.device_id).await? else {
            return Ok(self.superseded("removed"));
        };
        let record = &stored.record;
        if record.state != DeviceState::Active {
            return Ok(self.superseded("dead"));
        }
        if record.revision != req.revision || record.kid != req.e.kid {
            return Ok(self.superseded("registered_again"));
        }
        if self.now_ms() >= req.expires_ms {
            return Ok(self.expired(&req, 0, None));
        }
        let Ok(base) = relay_base(&self.config(), &record.relay_url) else {
            return Ok(self.dropped(&req, 0, Some("relay_not_allowed")));
        };
        if !self.claim_posted(&req).await? {
            return Ok(self.superseded("newer_posted"));
        }
        let url = send_url(&base);
        let base_key = base.as_str().to_string();
        let mut with_key = !self
            .no_idempotency
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&base_key);
        let mut waited_inline = false;
        loop {
            let mut body = json!({
                "handle": record.handle,
                "sender_id": record.sender_id,
                "kind": req.kind,
                "collapse_id": req.collapse_id,
                "ttl_s": self.ttl_left(&req),
                "e": req.e,
            });
            if with_key {
                body["idempotency_key"] = json!(req.message_id);
            }
            let answer = match self
                .relay
                .post(&url, &record.sender_secret, &body, self.request_timeout())
                .await
            {
                Ok(answer) => answer,
                Err(error) => {
                    let why = format!("relay unreachable ({})", error.0);
                    return self.later(&req, None, 0, None, why).await;
                }
            };
            let code = answer.code();
            let status = answer.status;
            match status {
                200..=299 => {
                    self.mark_ok(&stored).await;
                    Counters::bump(&self.counters.sent);
                    tracing::info!(device_id = %req.device_id, kind = req.kind.as_str(), attempt = req.attempt, "delivered to the relay");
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
                400 if with_key && refuses_idempotency_key(code.as_deref(), &answer.body) => {
                    tracing::info!(relay = %base_key, "the relay does not take idempotency_key yet; posting without it");
                    self.no_idempotency
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .insert(base_key.clone());
                    with_key = false;
                }
                400 => return Ok(self.dropped(&req, status, code.as_deref())),
                401 => {
                    return self
                        .dead(&req, DeadReason::SenderRevoked, status, code)
                        .await;
                }
                410 => return self.dead(&req, DeadReason::TokenDead, status, code).await,
                404 if code.as_deref() == Some("handle_unknown") => {
                    return self
                        .dead(&req, DeadReason::HandleUnknown, status, code)
                        .await;
                }
                404 => {
                    tracing::warn!(device_id = %req.device_id, code = code.as_deref().unwrap_or("-"), "the relay answered 404 without handle_unknown: check the device's relay_url; the device is kept");
                    let why = "relay answered 404".to_string();
                    return self.later(&req, None, status, code.as_deref(), why).await;
                }
                429 | 503 if answer.retry_after_s.is_some() => {
                    let wait = Duration::from_secs(answer.retry_after_s.unwrap_or(1).max(1));
                    if wait <= self.max_inline_wait && !waited_inline {
                        waited_inline = true;
                        tokio::time::sleep(wait).await;
                        continue;
                    }
                    let why = format!("relay answered {status}");
                    return self
                        .later(&req, Some(wait), status, code.as_deref(), why)
                        .await;
                }
                500..=599 => {
                    let why = format!("relay answered {status}");
                    return self.later(&req, None, status, code.as_deref(), why).await;
                }
                _ => return Ok(self.dropped(&req, status, code.as_deref())),
            }
        }
    }

    /// Keep `req` for another attempt after `wait` (a relay's
    /// `Retry-After`) or the backoff of its attempt; `expired` when that is
    /// past its TTL. An error only when the delayed set can't be written
    /// (the queue then retries the job).
    async fn later(
        &self,
        req: &DeliverRequest,
        wait: Option<Duration>,
        status: u16,
        code: Option<&str>,
        why: String,
    ) -> Result<DeliverResponse, ClientError> {
        let delay_ms = wait.map_or_else(|| backoff_ms(req.attempt), |w| w.as_millis() as i64);
        let due_ms = self.now_ms() + delay_ms;
        if due_ms >= req.expires_ms {
            return Ok(self.expired(req, status, code));
        }
        let mut next = req.clone();
        next.attempt = req.attempt.saturating_add(1);
        next.caller_worker_id = None;
        self.store
            .put_delayed(&Delayed {
                message_id: req.message_id.clone(),
                due_ms,
                message: next,
            })
            .await
            .map_err(|e| ClientError::Retry(format!("{why}; could not keep it for later: {e}")))?;
        Counters::bump(&self.counters.requeued);
        tracing::info!(device_id = %req.device_id, attempt = req.attempt, delay_ms, %why, "delivery kept for later");
        Ok(done(DeliveryState::Requeued, status, code))
    }

    /// Take `req.seq` as the newest for its device and collapse id. `false`
    /// when a newer one was taken already.
    async fn claim_posted(&self, req: &DeliverRequest) -> Result<bool, ClientError> {
        for _ in 0..CAS_ATTEMPTS {
            let current = self.store.posted(&req.device_id, &req.collapse_id).await?;
            if let Some((posted, _)) = &current {
                if posted.seq > req.seq {
                    return Ok(false);
                }
                if posted.seq == req.seq {
                    return Ok(true);
                }
            }
            let next = Posted {
                device_id: req.device_id.clone(),
                collapse_id: req.collapse_id.clone(),
                seq: req.seq,
                at_ms: self.now_ms(),
            };
            if self
                .store
                .set_posted(current.as_ref().map(|(_, raw)| raw), &next)
                .await?
            {
                return Ok(true);
            }
        }
        Err(ClientError::Conflict)
    }

    /// Queue every delayed delivery that is due (and forget those past
    /// their TTL). Run every 5 s.
    pub async fn sweep_delayed(&self) -> Result<usize, ClientError> {
        let now = self.now_ms();
        let mut queued = 0;
        for (delayed, raw) in self.store.all_delayed().await? {
            if delayed.due_ms > now {
                continue;
            }
            if now >= delayed.message.expires_ms {
                if self.store.delete_delayed(&delayed.message_id, &raw).await? {
                    self.expired(&delayed.message, 0, None);
                }
                continue;
            }
            match self.queue.enqueue(&delayed.message).await {
                Ok(()) => {
                    // Queued first, then forgotten: a failed delete queues it
                    // twice, which its seq and idempotency key absorb.
                    self.store.delete_delayed(&delayed.message_id, &raw).await?;
                    queued += 1;
                }
                Err(error) => {
                    tracing::warn!(%error, "could not queue a delayed delivery; kept for the next sweep");
                    break;
                }
            }
        }
        Ok(queued)
    }

    /// Forget posted sequences no message can need any more: older than
    /// any TTL, or of a device that is gone.
    pub async fn sweep_posted(&self) -> Result<usize, ClientError> {
        let cutoff = self.now_ms() - POSTED_KEPT_MS;
        let devices: std::collections::HashSet<String> = self
            .store
            .entries()
            .await?
            .iter()
            .map(|d| d.device_id().to_string())
            .collect();
        let mut removed = 0;
        for (posted, raw) in self.store.all_posted().await? {
            if (posted.at_ms < cutoff || !devices.contains(&posted.device_id))
                && self.store.delete_posted(&posted, &raw).await?
            {
                removed += 1;
            }
        }
        Ok(removed)
    }

    async fn dead(
        &self,
        req: &DeliverRequest,
        reason: DeadReason,
        status: u16,
        code: Option<String>,
    ) -> Result<DeliverResponse, ClientError> {
        self.mark_dead(req, reason).await?;
        Counters::bump(&self.counters.dead);
        Ok(done(DeliveryState::Dead, status, code.as_deref()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backoff_doubles_from_two_seconds_to_five_minutes() {
        assert_eq!(backoff_ms(0), 2_000);
        assert_eq!(backoff_ms(1), 4_000);
        assert_eq!(backoff_ms(6), 128_000);
        assert_eq!(backoff_ms(7), 256_000);
        assert_eq!(backoff_ms(8), 300_000);
        assert_eq!(backoff_ms(u32::MAX), 300_000);
    }
}
