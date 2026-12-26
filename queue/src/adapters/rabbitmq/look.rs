//! How a look at a DLQ leaves its messages there.
//!
//! RabbitMQ counts how often a message was returned to a quorum queue, and
//! past a limit it deletes the message, as a DLQ has no dead-letter exchange
//! of its own. The limit is 20 from 4.0 on, and any number by policy. A nack
//! counts up to 4.2, a channel or connection that closes on every version. So
//! where a nack counts nothing is handed back, and nowhere a message that was
//! returned before: it is written to the queue once more, which starts its
//! count anew, and only then is the old one taken away. A queue may refuse it:
//! then the old one is handed back after all, and the look ends there (see
//! `Taker::refused`). A worker that dies in between leaves the message there
//! twice. Nothing tells the copies from two messages that say the same, so
//! nobody drops one: put back, both run.

#![cfg(feature = "rabbitmq")]

use std::time::Duration;

use iii_sdk::fx::{Connect, Delete, Fx, Write};
use lapin::{
    BasicProperties, Channel, ErrorKind, ExchangeKind,
    message::Delivery,
    options::*,
    publisher_confirm::Confirmation,
    types::{AMQPValue, FieldTable},
};
use tokio::time::Instant;
use uuid::Uuid;

use crate::fx::{Jobs, RabbitMq};

/// How often the broker says that the message was returned.
const RETURNED: &str = "x-delivery-count";

/// How often a quorum queue gave the message to somebody, from 4.3 on.
const ACQUIRED: &str = "x-acquired-count";

/// Headers that are not written again: the broker's counters, and `CC`, which
/// would send the message to other queues too.
const LEFT_OUT: [&str; 3] = [RETURNED, ACQUIRED, "CC"];

/// So many commands go to a quorum queue before it says that it has them. The
/// broker's channel sends it 32 at most before it answers. The rest waits in
/// the channel and is lost when it closes (`rabbit_fifo_client`,
/// `SOFT_LIMIT`): of 300 acks 266 were.
const BATCH: usize = 30;

/// So many are written again at once where one command acks them all. A worker
/// that dies before the broker has gone by it leaves them there twice, and
/// some of the next ones, which were on their way: 127 were seen.
const WRITTEN_AT_ONCE: usize = 100;

/// How long the broker has to confirm a message. It does so in milliseconds,
/// or, while it is low on memory or disk, not at all.
const CONFIRM_DEADLINE: Duration = Duration::from_secs(5);

/// How long the broker may take to count one more of what was handed back.
/// After that somebody else has the ones that are missing.
const HAND_BACK_DEADLINE: Duration = Duration::from_secs(5);

/// How what a look took and leaves goes back to its queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leaves {
    /// A classic queue: handed back, it keeps its place.
    InPlace,
    /// A quorum queue where a nack is no return: handed back.
    Returned,
    /// A quorum queue where it is: written again, behind the others.
    Written,
}

/// The way into a queue: a user who may write only to the queue worker's own
/// names can't use the broker's default exchange.
#[derive(Debug, Clone)]
pub struct Way {
    pub exchange: String,
    pub key: String,
}

/// How many messages the broker counts in a queue.
pub async fn messages_in(channel: &Channel, queue_name: &str) -> lapin::Result<u64> {
    let options = QueueDeclareOptions {
        passive: true,
        ..Default::default()
    };
    let queue = channel
        .queue_declare(queue_name, options, FieldTable::default())
        .await
        .fx::<Connect<RabbitMq>>()?;
    Ok(u64::from(queue.message_count()))
}

/// Waits until the broker counts so many in the queue; `false` when no more
/// came for a while.
pub async fn until_counted(
    channel: &Channel,
    queue_name: &str,
    at_least: u64,
) -> lapin::Result<bool> {
    let (mut most, mut since) = (0, Instant::now());
    let mut pause = Duration::from_millis(5);
    loop {
        let count = messages_in(channel, queue_name).await?;
        if count >= at_least {
            return Ok(true);
        }
        if count > most {
            (most, since) = (count, Instant::now());
        }
        if since.elapsed() > HAND_BACK_DEADLINE {
            return Ok(false);
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(Duration::from_millis(100));
    }
}

/// Whether a queue that is there is a quorum queue. A declare with a type that
/// doesn't exist makes nothing: the broker refuses it, says which type the
/// queue has, and closes the channel. If it says something else, it may be one.
pub async fn is_quorum(channel: Channel, queue_name: &str) -> lapin::Result<bool> {
    let mut no_type = FieldTable::default();
    no_type.insert(
        "x-queue-type".into(),
        AMQPValue::LongString("iii-look".into()),
    );
    let options = QueueDeclareOptions {
        durable: true,
        ..Default::default()
    };
    let declared = channel
        .queue_declare(queue_name, options, no_type)
        .await
        .fx::<Connect<RabbitMq>>();
    match declared {
        Ok(_) => Ok(true),
        Err(e) => match e.kind() {
            ErrorKind::ProtocolError(said) => Ok(maybe_quorum(said.get_message().as_str())),
            _ => Err(e),
        },
    }
}

fn maybe_quorum(refusal: &str) -> bool {
    // A classic queue that was declared without a type has none on 3.13.
    let others = ["current is 'classic'", "current is none"];
    !others.iter().any(|current| refusal.contains(current))
}

/// Whether this broker counts a nack as a return. It doesn't say so, nor does
/// its client know its version, so one is tried, on a queue and an exchange of
/// its own.
pub async fn counts_nacks(channel: &Channel) -> lapin::Result<bool> {
    let queue_name = format!("iii.look.{}", Uuid::new_v4());
    let mut arguments = FieldTable::default();
    arguments.insert(
        "x-queue-type".into(),
        AMQPValue::LongString("quorum".into()),
    );
    // Should this end before it deletes the queue.
    arguments.insert("x-expires".into(), AMQPValue::LongInt(60_000));
    let options = QueueDeclareOptions {
        durable: true,
        ..Default::default()
    };
    channel
        .queue_declare(&queue_name, options, arguments)
        .await
        .fx::<Connect<RabbitMq>>()?;
    // It goes with its queue.
    let options = ExchangeDeclareOptions {
        auto_delete: true,
        ..Default::default()
    };
    let none = FieldTable::default;
    channel
        .exchange_declare(&queue_name, ExchangeKind::Fanout, options, none())
        .await
        .fx::<Connect<RabbitMq>>()?;
    let options = QueueBindOptions::default();
    channel
        .queue_bind(&queue_name, &queue_name, "", options, none())
        .await
        .fx::<Connect<RabbitMq>>()?;
    channel
        .confirm_select(ConfirmSelectOptions::default())
        .await
        .fx::<Connect<RabbitMq>>()?;
    let options = BasicPublishOptions::default();
    let properties = BasicProperties::default();
    channel
        .basic_publish(&queue_name, "", options, b"", properties)
        .await
        .fx::<Connect<RabbitMq>>()?
        .await?;

    let mut counts = true;
    if let Some(delivery) = first_of(channel, &queue_name).await? {
        let options = BasicNackOptions {
            requeue: true,
            multiple: false,
        };
        delivery.nack(options).await.fx::<Connect<RabbitMq>>()?;
        // Gone already is counted too: a limit of 0.
        let again = first_of(channel, &queue_name).await?;
        counts = again.is_none_or(|again| was_returned(&again));
    }
    channel
        .queue_delete(&queue_name, QueueDeleteOptions::default())
        .await
        .fx::<Connect<RabbitMq>>()?;
    Ok(counts)
}

async fn first_of(channel: &Channel, queue_name: &str) -> lapin::Result<Option<Delivery>> {
    let since = Instant::now();
    loop {
        let options = BasicGetOptions { no_ack: false };
        let got = channel
            .basic_get(queue_name, options)
            .await
            .fx::<Connect<RabbitMq>>()?;
        if let Some(message) = got {
            return Ok(Some(message.delivery));
        }
        if since.elapsed() > Duration::from_secs(1) {
            return Ok(None);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub fn was_returned(delivery: &Delivery) -> bool {
    counted(delivery, RETURNED)
}

/// Whether somebody had the message before, and handed it back. Only a quorum
/// queue says so, and only where a nack is no return.
pub fn was_out(delivery: &Delivery) -> bool {
    counted(delivery, ACQUIRED)
}

fn counted(delivery: &Delivery, count: &str) -> bool {
    let headers = delivery.properties.headers().as_ref();
    match headers.and_then(|headers| headers.inner().get(count)) {
        None | Some(AMQPValue::LongLongInt(0) | AMQPValue::LongInt(0)) => false,
        Some(_) => true,
    }
}

/// All it says but who sent it (`user_id`), which the broker takes only from
/// that user.
fn as_it_was(properties: &BasicProperties) -> BasicProperties {
    let mut again = BasicProperties::default();
    again = keep(
        again,
        properties.content_type(),
        BasicProperties::with_content_type,
    );
    again = keep(
        again,
        properties.content_encoding(),
        BasicProperties::with_content_encoding,
    );
    again = keep(
        again,
        properties.delivery_mode(),
        BasicProperties::with_delivery_mode,
    );
    again = keep(again, properties.priority(), BasicProperties::with_priority);
    again = keep(
        again,
        properties.correlation_id(),
        BasicProperties::with_correlation_id,
    );
    again = keep(again, properties.reply_to(), BasicProperties::with_reply_to);
    again = keep(
        again,
        properties.expiration(),
        BasicProperties::with_expiration,
    );
    again = keep(
        again,
        properties.message_id(),
        BasicProperties::with_message_id,
    );
    again = keep(
        again,
        properties.timestamp(),
        BasicProperties::with_timestamp,
    );
    again = keep(again, properties.kind(), BasicProperties::with_type);
    again = keep(again, properties.app_id(), BasicProperties::with_app_id);
    again = keep(
        again,
        properties.cluster_id(),
        BasicProperties::with_cluster_id,
    );
    if let Some(headers) = properties.headers() {
        let mut kept = headers.inner().clone();
        kept.retain(|name, _| !LEFT_OUT.contains(&name.as_str()));
        again = again.with_headers(kept.into());
    }
    again
}

/// `again` with one more property, when the message has it.
fn keep<T: Clone>(
    again: BasicProperties,
    value: &Option<T>,
    with: fn(BasicProperties, T) -> BasicProperties,
) -> BasicProperties {
    match value {
        Some(value) => with(again, value.clone()),
        None => again,
    }
}

/// Writes messages to their queue again, as they were and in this order, and
/// acks the old ones once the broker has the new ones. Answers the tags of the
/// ones it refused, or may have: lapin gives a message that found no queue to
/// the next confirm that comes, whichever message that is of, so of the ones
/// that were on their way with it none is taken away. `kept`: the first tag of the channel that is not settled
/// and is none of these. The channel confirms, and no consumer runs on it:
/// that would be sent the new ones too.
pub async fn write_again(
    channel: &Channel,
    way: &Way,
    messages: &[Delivery],
    mut kept: Option<u64>,
) -> anyhow::Result<Vec<u64>> {
    let mut refused = Vec::new();
    let mut left = messages;
    while !left.is_empty() {
        // From the first that is kept on they are acked one by one.
        let together = |of: &[Delivery]| {
            let last = of.iter().map(|message| message.delivery_tag).max();
            kept.is_none_or(|kept| last < Some(kept))
        };
        let mut size = WRITTEN_AT_ONCE.min(left.len());
        if !together(&left[..size]) {
            size = BATCH.min(size);
        }
        let batch;
        (batch, left) = left.split_at(size);
        let mut writing = Vec::new();
        for message in batch {
            let options = BasicPublishOptions {
                mandatory: true,
                ..Default::default()
            };
            let properties = as_it_was(&message.properties);
            let confirm = channel
                .basic_publish(&way.exchange, &way.key, options, &message.data, properties)
                // So a function that only looks can write: the message again,
                // and a second copy of it when the worker dies before the ack
                // below.
                .fx::<Write<Jobs>>()
                .fx::<Connect<RabbitMq>>()
                .await?;
            writing.push((message.delivery_tag, confirm));
        }
        let mut there_again = Vec::new();
        let mut not_there = Vec::new();
        let mut no_queue = false;
        for (tag, confirm) in writing {
            let confirmed = tokio::time::timeout(CONFIRM_DEADLINE, confirm).await;
            let confirmed =
                confirmed.map_err(|_| anyhow::anyhow!("RabbitMQ takes no messages now"))??;
            match confirmed {
                Confirmation::Ack(None) => there_again.push(tag),
                answer => {
                    not_there.push(tag);
                    no_queue |= answer.take_message().is_some();
                }
            }
        }
        if no_queue {
            not_there.append(&mut there_again);
        }
        if !not_there.is_empty() {
            tracing::warn!(
                ?way,
                count = not_there.len(),
                no_queue,
                "Dead letters were not written again"
            );
            kept = kept.into_iter().chain(not_there.iter().copied()).min();
            refused.append(&mut not_there);
        }
        let last = there_again.iter().max().copied();
        if let Some(last) = last.filter(|last| kept.is_none_or(|kept| *last < kept)) {
            let multiple = true;
            channel
                .basic_ack(last, BasicAckOptions { multiple })
                .fx::<Delete<Jobs>>()
                .fx::<Connect<RabbitMq>>()
                .await?;
            continue;
        }
        // The next batch's confirms say that the broker has these.
        for tag in there_again {
            let multiple = false;
            channel
                .basic_ack(tag, BasicAckOptions { multiple })
                .fx::<Delete<Jobs>>()
                .fx::<Connect<RabbitMq>>()
                .await?;
        }
    }
    Ok(refused)
}

/// The messages a look took and has not settled, by their tags.
#[derive(Debug, Default)]
pub struct Held {
    /// They are handed back.
    back: Vec<u64>,
    /// They go for good.
    out: Vec<u64>,
    /// They stay out until the broker says whether they are back in line.
    unconfirmed: Vec<u64>,
    /// The first tag of each consumer, and of each message that was got
    /// without one, in their order.
    firsts: Vec<u64>,
}

/// One command to the broker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Word {
    tag: u64,
    back: bool,
    /// All that are not settled before it too.
    multiple: bool,
    /// How many it settles.
    settles: u64,
}

impl Held {
    pub fn back(&mut self, tag: u64) {
        self.back.push(tag);
    }

    pub fn out(&mut self, tag: u64) {
        self.out.push(tag);
    }

    pub fn unconfirmed(&mut self, tag: u64) {
        self.unconfirmed.push(tag);
    }

    /// Another consumer's messages begin here.
    pub fn begins(&mut self, tag: u64) {
        self.firsts.push(tag);
    }

    pub fn unconfirmed_count(&self) -> u64 {
        self.unconfirmed.len() as u64
    }

    /// As few as can be: neighbours with one fate go in one, but for the ones
    /// after an unconfirmed one, which would go too. And one word is for one
    /// consumer's: the broker makes one command for each of them, and hands
    /// what several had back in the order of their names, which it draws
    /// (`rabbit_channel`, `foreach_per_queue`).
    fn words(&self) -> Vec<Word> {
        let first_out = self.unconfirmed.iter().min().copied().unwrap_or(u64::MAX);
        let back = self.back.iter().map(|tag| (*tag, true));
        let mut tags: Vec<_> = back
            .chain(self.out.iter().map(|tag| (*tag, false)))
            .collect();
        tags.sort_unstable();
        let whose = |tag: u64| self.firsts.partition_point(|first| *first <= tag);
        let mut words: Vec<Word> = Vec::new();
        for (tag, back) in tags {
            let multiple = tag < first_out;
            match words.last_mut() {
                Some(last) if multiple && last.back == back && whose(last.tag) == whose(tag) => {
                    last.tag = tag;
                    last.settles += 1;
                }
                _ => words.push(Word {
                    tag,
                    back,
                    multiple,
                    settles: 1,
                }),
            }
        }
        words
    }

    /// Settles them all but the unconfirmed. No other message of the channel
    /// is out.
    pub async fn settle(&mut self, channel: &Channel, queue_name: &str) -> lapin::Result<()> {
        let words = self.words();
        self.back.clear();
        self.out.clear();
        self.firsts.clear();
        if words.is_empty() {
            return Ok(());
        }
        let mut there = messages_in(channel, queue_name).await?;
        let mut counts = true;
        for (n, word) in words.into_iter().enumerate() {
            // The broker counts one that went back when it has all that was
            // said before. In so many words one did: no more than a few
            // hundred go out, which are a few consumers', and two words for
            // one consumer's are not the same.
            if counts && n % BATCH == 2 {
                counts = until_counted(channel, queue_name, there).await?;
            }
            let Word { tag, multiple, .. } = word;
            if word.back {
                let requeue = true;
                // Past the delivery limit of the queue, the broker deletes them.
                channel
                    .basic_nack(tag, BasicNackOptions { multiple, requeue })
                    .fx::<Delete<Jobs>>()
                    .fx::<Connect<RabbitMq>>()
                    .await?;
                there += word.settles;
            } else {
                channel
                    .basic_ack(tag, BasicAckOptions { multiple })
                    .fx::<Delete<Jobs>>()
                    .fx::<Connect<RabbitMq>>()
                    .await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(tag: u64, back: bool, multiple: bool, settles: u64) -> Word {
        Word {
            tag,
            back,
            multiple,
            settles,
        }
    }

    #[test]
    fn a_message_is_written_again_as_it_was_but_for_who_sent_it() {
        let with = |headers: &[&str]| {
            let mut table = FieldTable::default();
            for name in headers {
                table.insert((*name).into(), AMQPValue::LongLongInt(2));
            }
            BasicProperties::default()
                .with_content_type("application/json".into())
                .with_content_encoding("gzip".into())
                .with_headers(table)
                .with_delivery_mode(2)
                .with_priority(7)
                .with_correlation_id("c-1".into())
                .with_reply_to("answers".into())
                .with_expiration("60000".into())
                .with_message_id("m-1".into())
                .with_timestamp(1_790_000_000)
                .with_type("order".into())
                .with_app_id("shop".into())
                .with_cluster_id("one".into())
        };
        let had = with(&["x-death", RETURNED, ACQUIRED, "CC"]).with_user_id("shop".into());
        assert_eq!(as_it_was(&had), with(&["x-death"]));
        let none = BasicProperties::default();
        assert_eq!(as_it_was(&none), none);
    }

    #[test]
    fn neighbours_with_one_fate_go_in_one_word() {
        let mut held = Held::default();
        [1, 2, 3, 7, 9].into_iter().for_each(|tag| held.back(tag));
        [6, 5].into_iter().for_each(|tag| held.out(tag));
        assert_eq!(
            held.words(),
            [
                word(3, true, true, 3),
                word(6, false, true, 2),
                word(9, true, true, 2)
            ]
        );
    }

    #[test]
    fn what_a_pass_held_goes_back_in_one_but_for_the_unconfirmed() {
        let mut held = Held::default();
        [4, 1, 2, 5, 6].into_iter().for_each(|tag| held.back(tag));
        held.unconfirmed(3);
        assert_eq!(
            held.words(),
            [
                word(2, true, true, 2),
                word(4, true, false, 1),
                word(5, true, false, 1),
                word(6, true, false, 1)
            ]
        );
        assert_eq!(Held::default().words(), []);
    }

    #[test]
    fn what_each_consumer_had_goes_back_by_itself() {
        let mut held = Held::default();
        [1, 4, 6].into_iter().for_each(|first| held.begins(first));
        [1, 2, 3, 4, 5, 6]
            .into_iter()
            .for_each(|tag| held.back(tag));
        assert_eq!(
            held.words(),
            [
                word(3, true, true, 3),
                word(5, true, true, 2),
                word(6, true, true, 1)
            ]
        );
    }

    #[test]
    fn a_queue_is_a_quorum_queue_unless_the_broker_names_another_type() {
        let refusal = |current: &str| {
            format!(
                "PRECONDITION_FAILED - inequivalent arg 'x-queue-type' for queue 'orders' in \
                 vhost '/': received 'iii-look' but current is {current}"
            )
        };
        assert!(maybe_quorum(&refusal("'quorum'")));
        assert!(!maybe_quorum(&refusal("'classic'")));
        assert!(!maybe_quorum(&refusal("none")));
        // Its text ends at 255 bytes.
        assert!(maybe_quorum(&refusal("'classic'")[..120]));
    }
}
