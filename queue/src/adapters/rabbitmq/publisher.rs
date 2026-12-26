//! Publishes `Job`s to fanout exchanges, per-subscription queues, and
//! DLQs.
//!
//! 1:1 port of `engine/src/workers/queue/adapters/rabbitmq/publisher.rs` — no
//! engine dependency (pure `lapin::Channel` operations), ports verbatim.

#![cfg(feature = "rabbitmq")]

use crate::fx::RabbitMq;
use iii_sdk::fx::{Connect, Fx};
use std::sync::Arc;

use lapin::{
    Channel,
    options::*,
    types::{AMQPValue, FieldTable},
};

use super::naming::{EXCHANGE_PREFIX, RabbitNames};
use super::types::Job;

pub type Result<T> = std::result::Result<T, PublisherError>;

#[derive(Debug)]
pub enum PublisherError {
    Lapin(lapin::Error),
    Serialization(serde_json::Error),
    /// The broker did not ack the publish (a nack, e.g. `reject-publish`).
    Unconfirmed,
    /// The broker has no queue for it, and gave it back.
    NoQueue,
}

impl std::fmt::Display for PublisherError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PublisherError::Lapin(e) => write!(f, "RabbitMQ error: {}", e),
            PublisherError::Serialization(e) => write!(f, "Serialization error: {}", e),
            PublisherError::Unconfirmed => write!(f, "the broker did not confirm the publish"),
            PublisherError::NoQueue => write!(f, "RabbitMQ has no queue that takes it"),
        }
    }
}

impl std::error::Error for PublisherError {}

impl From<lapin::Error> for PublisherError {
    fn from(err: lapin::Error) -> Self {
        PublisherError::Lapin(err)
    }
}

impl From<serde_json::Error> for PublisherError {
    fn from(err: serde_json::Error) -> Self {
        PublisherError::Serialization(err)
    }
}

pub(super) trait AckOrErr {
    /// The broker took it, and did not give it back.
    fn ack_or_err(self) -> Result<()>;
    /// A queue took it. For what is published as `mandatory`: with no queue the
    /// broker gives it back, and acks it too.
    fn queue_or_err(self) -> Result<()>;
}

impl AckOrErr for lapin::publisher_confirm::Confirmation {
    fn ack_or_err(self) -> Result<()> {
        match self {
            Self::Ack(None) => Ok(()),
            _ => Err(PublisherError::Unconfirmed),
        }
    }

    fn queue_or_err(self) -> Result<()> {
        match self {
            Self::Ack(Some(_)) => Err(PublisherError::NoQueue),
            other => other.ack_or_err(),
        }
    }
}

fn properties_of(
    job: &Job,
    headers: Option<FieldTable>,
    expiration_ms: Option<u64>,
) -> lapin::BasicProperties {
    let mut properties = lapin::BasicProperties::default()
        .with_content_type("application/json".into())
        .with_delivery_mode(2)
        .with_headers(headers.unwrap_or_default());
    // Carry the job's priority through fanout publishes, requeues, and
    // DLQ-redrive republishes so ordering survives retries on priority
    // queues. No-op on queues without `x-max-priority`.
    if let Some(p) = job.priority {
        properties = properties.with_priority(p);
    }
    if let Some(ms) = expiration_ms {
        properties = properties.with_expiration(ms.to_string().into());
    }
    properties
}

pub struct Publisher {
    channel: Arc<Channel>,
}

impl Publisher {
    pub fn new(channel: Arc<Channel>) -> Self {
        Self { channel }
    }

    pub async fn publish(&self, topic: &str, job: &Job) -> Result<()> {
        let names = RabbitNames::new(topic);
        let headers = self.build_headers(job);
        self.publish_to_exchange(&names.exchange(), topic, job, Some(headers))
            .await
    }

    pub async fn requeue(
        &self,
        topic: &str,
        job: &Job,
        subscription_id: Option<&str>,
        delay_ms: u64,
    ) -> Result<()> {
        if let Some(id) = subscription_id {
            // Per-subscription retry queue: the message waits out `delay_ms`
            // there, then dead-letters onto the subscription's own queue
            // without re-fanning out to all subscribers.
            let names = RabbitNames::new(topic);
            let headers = self.build_headers(job);
            self.publish_to_exchange_after(
                "",
                &names.subscriber_retry(id),
                job,
                Some(headers),
                Some(delay_ms),
            )
            .await
        } else {
            self.publish(topic, job).await
        }
    }

    /// Put a dead-lettered job back for a redrive: onto its own subscription's
    /// queue when the DLQ belongs to one, so the topic's other subscribers do
    /// not get it again; fanned out otherwise. An error when no queue takes it:
    /// the dead letter must not go then.
    pub async fn redrive(
        &self,
        topic: &str,
        job: &Job,
        subscription_id: Option<&str>,
    ) -> Result<()> {
        let names = RabbitNames::new(topic);
        let (exchange, key) = match subscription_id {
            Some(id) => (String::new(), names.subscriber_queue(id)),
            None => (names.exchange(), topic.to_string()),
        };
        self.channel
            .basic_publish(
                &exchange,
                &key,
                BasicPublishOptions {
                    mandatory: true,
                    ..Default::default()
                },
                &serde_json::to_vec(job)?,
                properties_of(job, Some(self.build_headers(job)), None),
            )
            .await
            .fx::<Connect<RabbitMq>>()?
            .await?
            .queue_or_err()
    }

    pub async fn publish_to_dlq(
        &self,
        topic: &str,
        job: &Job,
        error: &str,
        subscription_id: Option<&str>,
    ) -> Result<()> {
        let names = RabbitNames::new(topic);
        let dlq_name = if let Some(id) = subscription_id {
            names.subscriber_dlq(id)
        } else {
            names.dlq()
        };

        let payload = serde_json::to_vec(&serde_json::json!({
            "job": job,
            "error": error,
            "exhausted_at": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64,
        }))?;

        let properties = lapin::BasicProperties::default()
            .with_content_type("application/json".into())
            .with_delivery_mode(2);

        self.channel
            .basic_publish(
                "",
                &dlq_name,
                BasicPublishOptions::default(),
                &payload,
                properties,
            )
            .await
            .fx::<Connect<RabbitMq>>()?
            .await?
            .ack_or_err()
    }

    async fn publish_to_exchange(
        &self,
        exchange: &str,
        routing_key: &str,
        job: &Job,
        headers: Option<FieldTable>,
    ) -> Result<()> {
        self.publish_to_exchange_after(exchange, routing_key, job, headers, None)
            .await
    }

    async fn publish_to_exchange_after(
        &self,
        exchange: &str,
        routing_key: &str,
        job: &Job,
        headers: Option<FieldTable>,
        expiration_ms: Option<u64>,
    ) -> Result<()> {
        let payload = serde_json::to_vec(job)?;
        let properties = properties_of(job, headers, expiration_ms);

        self.channel
            .basic_publish(
                exchange,
                routing_key,
                BasicPublishOptions::default(),
                &payload,
                properties,
            )
            .await
            .fx::<Connect<RabbitMq>>()?
            .await?
            .ack_or_err()
    }

    fn build_headers(&self, job: &Job) -> FieldTable {
        let mut headers = FieldTable::default();
        headers.insert(
            format!("x-{}-job-id", EXCHANGE_PREFIX).into(),
            AMQPValue::LongString(job.id.clone().into()),
        );
        headers.insert(
            format!("x-{}-attempts", EXCHANGE_PREFIX).into(),
            AMQPValue::LongUInt(job.attempts_made),
        );
        headers.insert(
            format!("x-{}-max-attempts", EXCHANGE_PREFIX).into(),
            AMQPValue::LongUInt(job.max_attempts),
        );
        headers.insert(
            format!("x-{}-created-at", EXCHANGE_PREFIX).into(),
            AMQPValue::LongString(job.created_at.to_string().into()),
        );
        headers
    }
}
