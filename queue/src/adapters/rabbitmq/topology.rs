//! RabbitMQ topology setup: fanout exchanges, per-subscription subscriber
//! queues, and the retry/DLX topology for function queues.
//!
//! 1:1 port of `engine/src/workers/queue/adapters/rabbitmq/topology.rs` — no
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

use super::naming::{FnQueueNames, RabbitNames};

pub type Result<T> = std::result::Result<T, TopologyError>;

#[derive(Debug)]
pub enum TopologyError {
    Lapin(lapin::Error),
}

impl std::fmt::Display for TopologyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TopologyError::Lapin(e) => write!(f, "RabbitMQ error: {}", e),
        }
    }
}

impl std::error::Error for TopologyError {}

impl From<lapin::Error> for TopologyError {
    fn from(err: lapin::Error) -> Self {
        TopologyError::Lapin(err)
    }
}

pub struct TopologyManager {
    channel: Arc<Channel>,
}

impl TopologyManager {
    pub fn new(channel: Arc<Channel>) -> Self {
        Self { channel }
    }

    pub async fn setup_topic(&self, topic: &str) -> Result<()> {
        let names = RabbitNames::new(topic);

        self.channel
            .exchange_declare(
                &names.exchange(),
                lapin::ExchangeKind::Fanout,
                ExchangeDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                FieldTable::default(),
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        tracing::debug!(topic = %topic, "RabbitMQ fanout exchange setup complete");
        Ok(())
    }

    pub async fn setup_subscriber_queue(
        &self,
        topic: &str,
        subscription_id: &str,
        max_priority: Option<u8>,
    ) -> Result<()> {
        let names = RabbitNames::new(topic);

        let queue_name = names.subscriber_queue(subscription_id);
        let dlq_name = names.subscriber_dlq(subscription_id);

        self.channel
            .queue_declare(
                &dlq_name,
                QueueDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                FieldTable::default(),
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        let mut retry_args = FieldTable::default();
        retry_args.insert(
            "x-dead-letter-exchange".into(),
            AMQPValue::LongString("".into()),
        );
        retry_args.insert(
            "x-dead-letter-routing-key".into(),
            AMQPValue::LongString(queue_name.as_str().into()),
        );
        self.channel
            .queue_declare(
                &names.subscriber_retry(subscription_id),
                QueueDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                retry_args,
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        let mut queue_args = FieldTable::default();
        with_max_priority(&mut queue_args, max_priority);

        self.channel
            .queue_declare(
                &queue_name,
                QueueDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                queue_args,
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        self.channel
            .queue_bind(
                &queue_name,
                &names.exchange(),
                "",
                QueueBindOptions::default(),
                FieldTable::default(),
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        tracing::debug!(
            topic = %topic,
            subscription_id = %subscription_id,
            queue = %queue_name,
            "RabbitMQ per-subscription queue setup complete"
        );
        Ok(())
    }

    pub async fn setup_function_queue(
        &self,
        queue_name: &str,
        _backoff_ms: u64,
        max_priority: Option<u8>,
    ) -> Result<()> {
        let names = FnQueueNames::new(queue_name);

        // Main exchange + queue with DLX to retry
        self.channel
            .exchange_declare(
                &names.exchange(),
                lapin::ExchangeKind::Direct,
                ExchangeDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                FieldTable::default(),
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        // DLX points to DLQ exchange: nack(requeue=false) sends exhausted
        // messages to DLQ automatically. Retry is handled explicitly by
        // the adapter (ack + publish to retry exchange).
        let mut main_queue_args = FieldTable::default();
        main_queue_args.insert(
            "x-dead-letter-exchange".into(),
            AMQPValue::LongString(names.dlq_exchange().into()),
        );
        // A priority queue must be declared with `x-max-priority`; declare the
        // retry queue with it too so retried messages keep their ordering (the
        // `priority` property survives dead-lettering). The DLQ stays plain.
        with_max_priority(&mut main_queue_args, max_priority);

        self.channel
            .queue_declare(
                &names.queue(),
                QueueDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                main_queue_args,
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        self.channel
            .queue_bind(
                &names.queue(),
                &names.exchange(),
                queue_name,
                QueueBindOptions::default(),
                FieldTable::default(),
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        // Retry exchange + queue (TTL -> back to main)
        self.channel
            .exchange_declare(
                &names.retry_exchange(),
                lapin::ExchangeKind::Direct,
                ExchangeDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                FieldTable::default(),
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        let mut retry_queue_args = FieldTable::default();
        // Each retry publish supplies a per-message expiration so the delay
        // can grow exponentially with the attempt number.
        retry_queue_args.insert(
            "x-dead-letter-exchange".into(),
            AMQPValue::LongString(names.exchange().into()),
        );
        retry_queue_args.insert(
            "x-dead-letter-routing-key".into(),
            AMQPValue::LongString(queue_name.into()),
        );
        with_max_priority(&mut retry_queue_args, max_priority);

        self.channel
            .queue_declare(
                &names.retry_queue(),
                QueueDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                retry_queue_args,
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        self.channel
            .queue_bind(
                &names.retry_queue(),
                &names.retry_exchange(),
                queue_name,
                QueueBindOptions::default(),
                FieldTable::default(),
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        // DLQ exchange + queue
        self.channel
            .exchange_declare(
                &names.dlq_exchange(),
                lapin::ExchangeKind::Direct,
                ExchangeDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                FieldTable::default(),
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        self.channel
            .queue_declare(
                &names.dlq(),
                QueueDeclareOptions {
                    durable: true,
                    ..Default::default()
                },
                FieldTable::default(),
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        self.channel
            .queue_bind(
                &names.dlq(),
                &names.dlq_exchange(),
                queue_name,
                QueueBindOptions::default(),
                FieldTable::default(),
            )
            .await
            .fx::<Connect<RabbitMq>>()?;

        tracing::debug!(queue = %queue_name, "Function queue RabbitMQ topology setup complete");
        Ok(())
    }
}

/// Insert the `x-max-priority` declaration argument when a priority level is
/// configured, turning the queue into a RabbitMQ priority queue. Declared as a
/// signed integer (`AMQPValue::LongInt`) to match the canonical client encoding;
/// the value is fixed at queue-creation time and cannot be changed later.
fn with_max_priority(args: &mut FieldTable, max_priority: Option<u8>) {
    if let Some(max) = max_priority {
        args.insert("x-max-priority".into(), AMQPValue::LongInt(max as i32));
    }
}
