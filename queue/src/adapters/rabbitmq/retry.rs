//! Retry/DLQ decision logic for topic-fanout jobs: requeue while attempts
//! remain, publish to DLQ once exhausted.
//!
//! 1:1 port of `engine/src/workers/queue/adapters/rabbitmq/retry.rs` — no
//! engine dependency, ports verbatim.

#![cfg(feature = "rabbitmq")]

use std::sync::Arc;

use super::publisher::Publisher;
use super::types::Job;

/// One day.
const MAX_RETRY_DELAY_MS: u64 = 86_400_000;

pub type Result<T> = std::result::Result<T, RetryError>;

#[derive(Debug)]
pub enum RetryError {
    Publisher(super::publisher::PublisherError),
}

impl std::fmt::Display for RetryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RetryError::Publisher(e) => write!(f, "Publisher error: {}", e),
        }
    }
}

impl std::error::Error for RetryError {}

impl From<super::publisher::PublisherError> for RetryError {
    fn from(err: super::publisher::PublisherError) -> Self {
        RetryError::Publisher(err)
    }
}

pub struct RetryHandler {
    publisher: Arc<Publisher>,
}

impl RetryHandler {
    pub fn new(publisher: Arc<Publisher>) -> Self {
        Self { publisher }
    }

    pub async fn handle_success(&self, topic: &str, job: &Job) -> Result<()> {
        tracing::debug!(
            job_id = %job.id,
            topic = %topic,
            "Job completed successfully"
        );
        Ok(())
    }

    pub async fn handle_failure(
        &self,
        topic: &str,
        job: &mut Job,
        error: &str,
        subscription_id: Option<&str>,
        backoff_ms: u64,
    ) -> Result<()> {
        job.increment_attempts();

        if job.is_exhausted() {
            self.publisher
                .publish_to_dlq(topic, job, error, subscription_id)
                .await?;

            tracing::warn!(
                job_id = %job.id,
                topic = %topic,
                attempts = job.attempts_made,
                "Job exhausted retries, moved to DLQ"
            );
        } else {
            // `backoff_ms * 2^(attempts - 1)`: the first retry waits one base.
            // Capped: RabbitMQ refuses an expiration past ~10 years and closes the channel.
            let delay_ms = backoff_ms
                .saturating_mul(2u64.saturating_pow(job.attempts_made.saturating_sub(1)))
                .min(MAX_RETRY_DELAY_MS);
            self.publisher
                .requeue(topic, job, subscription_id, delay_ms)
                .await?;

            tracing::debug!(
                job_id = %job.id,
                topic = %topic,
                attempts = job.attempts_made,
                "Job requeued for retry"
            );
        }

        Ok(())
    }
}
