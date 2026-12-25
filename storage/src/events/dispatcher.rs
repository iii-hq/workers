//! Turns a normalized object event into a call of `storage::on-object-created`
//! or `storage::on-object-deleted` and answers whether its targets acked.
//! Notifications sources use the answer to decide whether to ack the upstream
//! message.

use crate::events::normalize::{EventKind, ObjectEventNormalized};
use crate::events::object_created::ObjectCreatedEvent;
use crate::events::object_deleted::ObjectDeletedEvent;
use crate::events::source::{self, Delivery};
use crate::fx::{OnObjectCreated, OnObjectDeleted};
use iii_sdk::fx::{Call, Fx};
use iii_sdk::{Call as Invocation, CallRequest, IIIClient};
use serde_json::{Value, json};

#[async_trait::async_trait]
pub trait EventDispatcher: Send + Sync {
    /// Returns `true` only when every matching target acked. With nothing
    /// observing the bucket it returns `true`, so notifications sources don't
    /// get stuck redelivering messages no one is watching for.
    async fn dispatch(&self, event: ObjectEventNormalized) -> bool {
        match event.event_kind {
            EventKind::Created => self.dispatch_created(event).await,
            EventKind::Deleted => self.dispatch_deleted(event).await,
        }
    }

    /// [`dispatch`](Self::dispatch) of a `Created` event.
    async fn dispatch_created(&self, event: ObjectEventNormalized) -> bool;

    /// [`dispatch`](Self::dispatch) of a `Deleted` event.
    async fn dispatch_deleted(&self, event: ObjectEventNormalized) -> bool;
}

pub struct EngineDispatcher {
    pub iii: IIIClient,
}

impl EngineDispatcher {
    pub fn new(iii: IIIClient) -> Self {
        Self { iii }
    }

    /// The payload and the timeout of the call of the object function of
    /// `event`, or the answer at once: `true` when nothing observes the
    /// bucket or the key is the worker's own.
    fn prepare(&self, event: ObjectEventNormalized) -> Result<(Value, u64), bool> {
        // The worker's own keys (the S3 delete probe) are nobody's event.
        if crate::backend::is_reserved_key(&event.key) {
            return Err(true);
        }
        let function_id = source::function_id(event.event_kind);
        // One hash lookup on the bucket's key: an event nobody watches is
        // never built.
        let probe = Invocation {
            input: json!({ "bucket": event.bucket }),
            ..Invocation::default()
        };
        if !self.iii.is_observed_for(function_id, &probe) {
            return Err(true);
        }
        let timeout_ms = source::delivery_timeout_ms(&self.iii, function_id, &event.bucket);
        // The function-facing event payload: the shape the typed event structs
        // in object_{created,deleted}.rs serialize to.
        let payload = match event.event_kind {
            EventKind::Created => serde_json::to_value(ObjectCreatedEvent::from(event)),
            EventKind::Deleted => serde_json::to_value(ObjectDeletedEvent::from(event)),
        };
        let payload = payload.expect("an event is texts, a number and dates");
        Ok((payload, timeout_ms))
    }
}

#[async_trait::async_trait]
impl EventDispatcher for EngineDispatcher {
    async fn dispatch_created(&self, event: ObjectEventNormalized) -> bool {
        let function_id = source::function_id(EventKind::Created);
        let (payload, timeout_ms) = match self.prepare(event) {
            Ok(prepared) => prepared,
            Err(answer) => return answer,
        };
        let request = CallRequest {
            timeout_ms: Some(timeout_ms),
            ..CallRequest::new(function_id, payload)
        }
        .fx::<Call<OnObjectCreated>>();
        ack_of(function_id, self.iii.call(request).await)
    }

    async fn dispatch_deleted(&self, event: ObjectEventNormalized) -> bool {
        let function_id = source::function_id(EventKind::Deleted);
        let (payload, timeout_ms) = match self.prepare(event) {
            Ok(prepared) => prepared,
            Err(answer) => return answer,
        };
        let request = CallRequest {
            timeout_ms: Some(timeout_ms),
            ..CallRequest::new(function_id, payload)
        }
        .fx::<Call<OnObjectDeleted>>();
        ack_of(function_id, self.iii.call(request).await)
    }
}

/// Whether the answer of a call of `function_id` acks.
fn ack_of(function_id: &str, answer: Result<Value, iii_sdk::Error>) -> bool {
    match answer {
        Ok(answer) => acked(&answer),
        Err(error) => {
            tracing::warn!(function_id, error = %error, "object event call failed; not acking");
            false
        }
    }
}

/// The `{ acked }` answer of an object function; anything else is not an
/// ack.
fn acked(answer: &Value) -> bool {
    serde_json::from_value::<Delivery>(answer.clone())
        .map(|delivery| delivery.acked)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `prepare` expects each event to serialize, whatever its dates.
    #[test]
    fn an_event_with_the_widest_dates_serializes() {
        for date in [
            chrono::DateTime::<chrono::Utc>::MIN_UTC,
            chrono::DateTime::<chrono::Utc>::MAX_UTC,
        ] {
            let created = ObjectCreatedEvent {
                bucket: "b".into(),
                key: "k".into(),
                size: u64::MAX,
                etag: "e".into(),
                content_type: None,
                created_at: date,
                raw_event_id: "r".into(),
            };
            let deleted = ObjectDeletedEvent {
                bucket: "b".into(),
                key: "k".into(),
                deleted_at: date,
                raw_event_id: "r".into(),
            };
            assert!(serde_json::to_value(created).is_ok());
            assert!(serde_json::to_value(deleted).is_ok());
        }
    }

    #[test]
    fn only_an_acked_answer_acks() {
        assert!(acked(&json!({ "acked": true })));
        assert!(!acked(&json!({ "acked": false })));
        assert!(!acked(&Value::Null));
        assert!(!acked(&json!({ "ack": true })));
    }
}
