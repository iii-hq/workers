//! Publishes `Job`s to fanout exchanges, per-subscription queues, and
//! DLQs.
//!
//! 1:1 port of `engine/src/workers/queue/adapters/rabbitmq/publisher.rs` — no
//! engine dependency (pure `lapin::Channel` operations), ports verbatim.

#![cfg(feature = "rabbitmq")]

use std::sync::Arc;

use lapin::{
    Channel,
    options::*,
    publisher_confirm::Confirmation,
    types::{AMQPValue, FieldTable},
};

use super::naming::{EXCHANGE_PREFIX, RabbitNames};
use super::types::Job;

pub type Result<T> = std::result::Result<T, PublisherError>;

#[derive(Debug)]
pub enum PublisherError {
    Lapin(lapin::Error),
    /// The broker answered that it did not take the message.
    Refused,
    Serialization(serde_json::Error),
}

impl std::fmt::Display for PublisherError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PublisherError::Lapin(e) => write!(f, "RabbitMQ error: {}", e),
            PublisherError::Refused => write!(f, "RabbitMQ did not take the message"),
            PublisherError::Serialization(e) => write!(f, "Serialization error: {}", e),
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

fn taken(confirmation: &Confirmation) -> Result<()> {
    match confirmation {
        Confirmation::Nack(_) => Err(PublisherError::Refused),
        Confirmation::Ack(_) | Confirmation::NotRequested => Ok(()),
    }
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
    ) -> Result<()> {
        if let Some(id) = subscription_id {
            // Per-subscription queue: publish directly to the subscription's
            // queue (default exchange) to avoid re-fanning out to all subscribers.
            let names = RabbitNames::new(topic);
            let queue_name = names.subscriber_queue(id);
            let headers = self.build_headers(job);
            self.publish_to_exchange("", &queue_name, job, Some(headers))
                .await
        } else {
            self.publish(topic, job).await
        }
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

        let confirmation = self
            .channel
            .basic_publish(
                "",
                &dlq_name,
                BasicPublishOptions::default(),
                &payload,
                properties,
            )
            .await?
            .await?;

        taken(&confirmation)
    }

    async fn publish_to_exchange(
        &self,
        exchange: &str,
        routing_key: &str,
        job: &Job,
        headers: Option<FieldTable>,
    ) -> Result<()> {
        let payload = serde_json::to_vec(job)?;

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

        let confirmation = self
            .channel
            .basic_publish(
                exchange,
                routing_key,
                BasicPublishOptions::default(),
                &payload,
                properties,
            )
            .await?
            .await?;

        taken(&confirmation)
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
