//! Looks at a DLQ's messages, and leaves them there.
//!
//! RabbitMQ counts how often a message was returned to a quorum queue, and
//! past a limit it deletes the message, as a DLQ has no dead-letter exchange
//! of its own. The limit is 20 from 4.0 on, and any number by policy. A nack
//! counts up to 4.2, a channel or connection that closes on every version. So
//! a message that was returned before is not returned again: it is written to
//! the queue once more, which starts its count anew, and only then is the old
//! one taken away. A worker that dies in between leaves the message there
//! twice, and [`PutBack`] keeps it from running twice.

#![cfg(feature = "rabbitmq")]

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use lapin::{
    BasicProperties, Channel,
    message::Delivery,
    options::*,
    publisher_confirm::{Confirmation, PublisherConfirm},
    types::{AMQPValue, FieldTable},
};

/// How often the broker says that the message was returned.
const RETURNED: &str = "x-delivery-count";

/// Headers that are not written again: the broker's counters, and `CC`, which
/// would send the message to other queues too.
const LEFT_OUT: [&str; 3] = [RETURNED, "x-acquired-count", "CC"];

/// So many are written again at once, and their old ones acked together. The
/// broker's channel sends a quorum queue 32 commands at most before the queue
/// answers, and an ack of a message that came by `basic.get` is one. The rest
/// waits in the channel and is lost when it closes (`rabbit_fifo_client`,
/// `SOFT_LIMIT`): of 300 acks 266 were. The confirms of a batch say that
/// nothing sent before it still waits.
const BATCH: usize = 30;

/// How long the caller waits for the messages to be back. A broker that takes
/// none for now (low on memory or disk) gets them later.
const WAIT: Duration = Duration::from_secs(5);

/// No more came back for so long: somebody else has the rest.
const QUIET: Duration = Duration::from_secs(1);

pub struct Look {
    /// Its own: when the look is over, all that came on it is settled.
    channel: Channel,
    queue_name: String,
    /// It gives no more than so many: what comes after them was not there
    /// when it began, or was written again by it.
    most: u32,
    /// How many are in the queue when all that stay are back.
    staying: u32,
    /// The last one to hand back.
    back: Option<u64>,
    /// The ones that are being written again, by their tags.
    writing: Vec<(u64, PublisherConfirm)>,
}

impl Look {
    /// Looks at the first `most` messages, all when `None`. An error when the
    /// broker has no such queue.
    pub async fn begin(
        channel: Channel,
        queue_name: String,
        most: Option<u64>,
    ) -> lapin::Result<Self> {
        let here = messages_in(&channel, &queue_name).await?;
        channel
            .confirm_select(ConfirmSelectOptions::default())
            .await?;
        let most = most.map_or(u32::MAX, |most| most.min(u64::from(u32::MAX)) as u32);
        Ok(Self {
            channel,
            most: here.min(most),
            staying: here,
            queue_name,
            back: None,
            writing: Vec::new(),
        })
    }

    pub fn channel(&self) -> &Channel {
        &self.channel
    }

    /// The next one. The caller acks it, or says that it stays ([`Self::leave`]).
    pub async fn next(&mut self) -> lapin::Result<Option<Delivery>> {
        if self.most == 0 {
            return Ok(None);
        }
        self.most -= 1;
        let options = BasicGetOptions { no_ack: false };
        let message = self.channel.basic_get(&self.queue_name, options).await?;
        if message.is_some() {
            self.staying = self.staying.saturating_sub(1);
        }
        Ok(message.map(|message| message.delivery))
    }

    /// It stays in the queue. It is held until the look is over: one handed
    /// back at once would be the next to come, again and again.
    pub async fn leave(&mut self, delivery: &Delivery) -> lapin::Result<()> {
        self.staying += 1;
        if !was_returned(delivery) {
            self.back = Some(delivery.delivery_tag);
            return Ok(());
        }
        let options = BasicPublishOptions {
            mandatory: true,
            ..Default::default()
        };
        let properties = as_it_was(&delivery.properties);
        let confirm = self
            .channel
            .basic_publish("", &self.queue_name, options, &delivery.data, properties)
            .await?;
        self.writing.push((delivery.delivery_tag, confirm));
        if self.writing.len() >= BATCH {
            self.written().await?;
        }
        Ok(())
    }

    /// The old ones go when the broker has the new ones, never before.
    async fn written(&mut self) -> lapin::Result<()> {
        let mut there_again = Vec::new();
        for (tag, confirm) in self.writing.drain(..) {
            match confirm.await? {
                Confirmation::Ack(None) => there_again.push(tag),
                refused => {
                    tracing::warn!(queue = %self.queue_name, ?refused, "A dead letter was not written again");
                    self.back = self.back.max(Some(tag));
                }
            }
        }
        for tag in there_again {
            let one = BasicAckOptions { multiple: false };
            self.channel.basic_ack(tag, one).await?;
        }
        Ok(())
    }

    /// The look is over: the ones that stay go back. Until the broker counts
    /// them it doesn't give them either, and the next look would say of one of
    /// them that it isn't there.
    pub async fn end(mut self) {
        let back = tokio::spawn(async move {
            if let Err(e) = self.hand_back().await {
                tracing::warn!(queue = %self.queue_name, error = ?e, "Failed to hand dead letters back");
            }
        });
        let _ = tokio::time::timeout(WAIT, back).await;
    }

    async fn hand_back(&mut self) -> lapin::Result<()> {
        self.written().await?;
        if let Some(last) = self.back {
            let all = BasicNackOptions {
                multiple: true,
                requeue: true,
            };
            self.channel.basic_nack(last, all).await?;
        }
        let (mut most, mut since) = (0, Instant::now());
        let mut pause = Duration::from_millis(5);
        loop {
            let count = messages_in(&self.channel, &self.queue_name).await?;
            if count > most {
                (most, since) = (count, Instant::now());
            }
            if count >= self.staying || since.elapsed() > QUIET {
                return Ok(());
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(Duration::from_millis(100));
        }
    }
}

/// How many messages the broker counts in a queue. An error when it has no
/// such queue.
async fn messages_in(channel: &Channel, queue_name: &str) -> lapin::Result<u32> {
    let passive = QueueDeclareOptions {
        passive: true,
        ..Default::default()
    };
    let queue = channel
        .queue_declare(queue_name, passive, FieldTable::default())
        .await?;
    Ok(queue.message_count())
}

fn was_returned(delivery: &Delivery) -> bool {
    let headers = delivery.properties.headers().as_ref();
    match headers.and_then(|headers| headers.inner().get(RETURNED)) {
        None | Some(AMQPValue::LongLongInt(0) | AMQPValue::LongInt(0)) => false,
        Some(_) => true,
    }
}

fn as_it_was(properties: &BasicProperties) -> BasicProperties {
    let Some(headers) = properties.headers() else {
        return properties.clone();
    };
    let mut kept = headers.inner().clone();
    kept.retain(|name, _| !LEFT_OUT.contains(&name.as_str()));
    properties.clone().with_headers(kept.into())
}

/// How many dead letters [`PutBack`] knows.
const KNOWN: usize = 100_000;

/// The dead letters this worker put back in line: what each was, by its id.
/// One that gave up again since is another one, by its time or its deaths.
#[derive(Default)]
pub struct PutBack(Mutex<HashMap<String, u64>>);

impl PutBack {
    pub fn add(&self, id: String, delivery: &Delivery) {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if known.len() >= KNOWN {
            known.clear();
        }
        known.insert(id, what_it_is(delivery));
    }

    /// Whether this is a second copy of one that is back in line already.
    pub fn has(&self, id: &str, delivery: &Delivery) -> bool {
        let known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.get(id) == Some(&what_it_is(delivery))
    }
}

/// The same for two copies of one dead letter, however often each was given.
fn what_it_is(delivery: &Delivery) -> u64 {
    let mut hasher = DefaultHasher::new();
    delivery.data.hash(&mut hasher);
    let headers = delivery.properties.headers().iter();
    for (name, value) in headers.flat_map(|headers| headers.inner()) {
        if !LEFT_OUT.contains(&name.as_str()) {
            format!("{name}={value:?}").hash(&mut hasher);
        }
    }
    hasher.finish()
}
