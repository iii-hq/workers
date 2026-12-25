//! Takes a queue's messages from its head to look at them, and leaves them
//! there (see [`super::look`]).
//!
//! One by one (`basic.get`) each costs a round trip, and a quorum queue writes
//! to its log for each: 6,000 took one 35 s. A consumer is sent many at once:
//! the same 6,000 come in half a second. It gets no more than it may hold
//! unsettled, and that can't be raised while it runs, so one follows another.
//!
//! Each holds more than the last. What one consumer had goes back to a classic
//! queue in one step, which takes longer the longer the queue is: 50,000 of
//! 60,000 were back after 4.3 s when each had 200, and after 0.7 s with 2,000.

#![cfg(feature = "rabbitmq")]

use std::{collections::VecDeque, time::Duration};

use futures::{FutureExt, StreamExt};
use iii_sdk::fx::{Connect, Fx};
use lapin::{Channel, Consumer, message::Delivery, options::*, types::FieldTable};
use tokio::time::Instant;

use super::look::{
    Held, Leaves, Way, messages_in, until_counted, was_out, was_returned, write_again,
};
use crate::fx::RabbitMq;

/// How many messages one consumer may hold: from so many up to so many.
const WINDOW: u64 = 200;
const LARGEST_WINDOW: u64 = 2_000;

/// About how many bytes it may hold. The broker counts only messages, so the
/// largest one seen says how many fit.
const WINDOW_BYTES: u64 = 4 * 1024 * 1024;

/// How many the first one may hold, when no size is known yet.
const FIRST_WINDOW: u64 = 16;

/// How many the next consumer may hold: as many as were given before it, so
/// that a search which ends early has not taken many more than it needed.
fn window(given: u64, largest: u64) -> u64 {
    match largest {
        0 => FIRST_WINDOW,
        size => given.clamp(WINDOW, LARGEST_WINDOW).min(WINDOW_BYTES / size),
    }
}

/// Up to so many messages, and about so many bytes, all are taken to keep
/// their order after a look at some. That takes time and, where they are
/// written again, room in the broker's log. Of more another look has others.
const TURNED_ROUND: u64 = 10_000;
const TURNED_ROUND_BYTES: u64 = 64 * 1024 * 1024;

/// Nothing came for so long: there may be no more, and the broker is asked.
const QUIET: Duration = Duration::from_millis(20);

/// As [`QUIET`], once as many came as there were at first.
const BRIEF: Duration = Duration::from_millis(2);

pub struct Taker {
    channel: Channel,
    queue_name: String,
    way: Way,
    leaves: Leaves,
    /// It may write to the queue.
    writes: bool,
    /// It gives no more than so many.
    most: u64,
    /// It gives none after this.
    until: Option<Instant>,
    /// How many there were at first.
    here: u64,
    running: Option<Running>,
    /// The next one that comes is the first of another consumer.
    begins: bool,
    /// The ones that came and were not given.
    came: VecDeque<Delivery>,
    /// How many came in all.
    taken: u64,
    given: u64,
    /// The tag of the last one given, until it is left.
    last_given: Option<u64>,
    /// The first tag that is out and not to be written again: one that was
    /// given and not left at once, or that is handed back at the end.
    kept: Option<u64>,
    /// The last one that came was out before.
    was_out: bool,
    /// The bytes of the largest that came, and of all of them.
    largest: u64,
    bytes: u64,
    /// It gave all there were.
    whole: bool,
    /// Left, and not written again yet: that waits for the consumer to end,
    /// which would be sent more meanwhile.
    left: Vec<Delivery>,
    /// How many were written again. They come behind all there were at first.
    written: u64,
    /// The queue refused one that had to be written again, and has it back in
    /// the way that counts.
    refused: bool,
    /// What else is to be settled at the end.
    pub held: Held,
}

/// A consumer, and how many more it may be sent.
struct Running {
    consumer: Consumer,
    room: u64,
}

/// How far a [`Taker`] came.
#[derive(Debug, Clone, Copy)]
pub struct Rest {
    /// How many it gave.
    pub given: u64,
    /// How many there are: in the queue, and out of it for now.
    pub all: u64,
    /// It gave all of them.
    pub whole: bool,
}

impl Taker {
    /// The channel confirms what is published on it.
    pub fn new(channel: Channel, queue_name: String, way: Way, here: u64, leaves: Leaves) -> Self {
        Self {
            channel,
            queue_name,
            way,
            leaves,
            writes: true,
            most: u64::MAX,
            until: None,
            here,
            running: None,
            begins: true,
            came: VecDeque::new(),
            taken: 0,
            given: 0,
            last_given: None,
            kept: None,
            was_out: false,
            largest: 0,
            bytes: 0,
            whole: false,
            left: Vec::new(),
            written: 0,
            refused: false,
            held: Held::default(),
        }
    }

    /// The broker takes no messages now: one that was returned before is only
    /// handed back.
    pub fn never_writes(&mut self) {
        self.writes = false;
    }

    pub fn at_most(&mut self, most: u64) {
        self.most = most;
    }

    pub fn until(&mut self, until: Instant) {
        self.until = Some(until);
    }

    pub fn channel(&self) -> &Channel {
        &self.channel
    }

    /// How many there were at first.
    pub fn here(&self) -> u64 {
        self.here
    }

    pub fn leaves(&self) -> Leaves {
        self.leaves
    }

    /// Whether the queue refused what had to be written to it again: then it
    /// gives no more, as each one it takes would count as returned.
    pub fn refused(&self) -> bool {
        self.refused
    }

    /// The next one; `None` at the end of the queue, after `most`, when the
    /// time is over, or once it was [`Self::refused`]. The caller settles it or
    /// [`Self::leave`]s it.
    pub async fn next_letter(&mut self) -> anyhow::Result<Option<Delivery>> {
        if let Some(tag) = self.last_given.take() {
            self.keep(tag);
        }
        loop {
            self.whole |= self.came.is_empty() && self.been_round();
            let late = self.until.is_some_and(|until| Instant::now() >= until);
            if self.whole || self.refused || self.given >= self.most || late {
                return Ok(None);
            }
            if let Some(delivery) = self.came.pop_front() {
                self.given += 1;
                self.last_given = Some(delivery.delivery_tag);
                return Ok(Some(delivery));
            }
            let Some(running) = self.running.as_mut().filter(|running| running.room > 0) else {
                self.renew().await?;
                continue;
            };
            let wait = match self.given < self.here {
                true => QUIET,
                false => BRIEF,
            };
            match tokio::time::timeout(wait, running.consumer.next()).await {
                Ok(Some(delivery)) => {
                    let delivery = delivery?;
                    running.room -= 1;
                    let room = running.room;
                    self.arrived(delivery);
                    // Much larger than the ones before it: no more like this one.
                    if self.largest * room > 2 * WINDOW_BYTES {
                        self.cancel().await?;
                    }
                }
                // The broker ended it. If the queue is gone the next one says so.
                Ok(None) => self.running = None,
                // What it was sent is here once it ended. One more by itself
                // could be one that was written again.
                Err(_) if self.goes_round() => {
                    self.cancel().await?;
                    let ready = messages_in(&self.channel, &self.queue_name).await?;
                    self.whole = self.came.is_empty() && ready == 0;
                }
                Err(_) => self.whole = self.nothing_left().await?,
            }
        }
    }

    /// Behind the ones that were there at first come the ones it wrote again.
    fn goes_round(&self) -> bool {
        self.leaves == Leaves::Written || self.written > 0
    }

    fn been_round(&self) -> bool {
        self.goes_round() && self.taken >= self.here
    }

    /// It stays in the queue.
    pub fn leave(&mut self, delivery: Delivery) {
        self.last_given.take_if(|tag| *tag == delivery.delivery_tag);
        if self.leaves == Leaves::Written || (self.writes && was_returned(&delivery)) {
            self.left.push(delivery);
        } else {
            self.held.back(delivery.delivery_tag);
            self.keep(delivery.delivery_tag);
        }
    }

    fn keep(&mut self, tag: u64) {
        self.kept = Some(self.kept.map_or(tag, |kept| kept.min(tag)));
    }

    fn arrived(&mut self, delivery: Delivery) {
        self.taken += 1;
        if std::mem::take(&mut self.begins) {
            self.held.begins(delivery.delivery_tag);
        }
        self.was_out = was_out(&delivery);
        self.bytes += delivery.data.len() as u64;
        self.largest = self.largest.max(delivery.data.len() as u64).max(1);
        self.came.push_back(delivery);
    }

    /// One consumer after another, each with room for a window more.
    async fn renew(&mut self) -> anyhow::Result<()> {
        self.cancel().await?;
        if !self.came.is_empty() {
            return Ok(());
        }
        self.write_left().await?;
        if self.refused || self.been_round() {
            return Ok(());
        }
        let more = match self.goes_round() {
            true => self.here - self.taken,
            false => u64::MAX,
        };
        // The first is written again before any other is taken: where that is
        // refused, it is the only one that was returned.
        let alone = self.leaves == Leaves::Written && self.taken == 0;
        let window = window(self.given, self.largest)
            .min(if alone { 1 } else { u64::MAX })
            .min(self.most - self.given)
            .min(more)
            .max(1);
        self.channel
            .basic_qos(window as u16, BasicQosOptions::default())
            .await
            .fx::<Connect<RabbitMq>>()?;
        let consumer = self
            .channel
            .basic_consume(
                self.queue_name.as_str(),
                "",
                BasicConsumeOptions::default(),
                FieldTable::default(),
            )
            .await
            .fx::<Connect<RabbitMq>>()?;
        let room = window;
        self.running = Some(Running { consumer, room });
        self.begins = true;
        Ok(())
    }

    /// Whether the queue has no more. What it sent before it said so can still
    /// be on its way in the broker, and is here once that answers again.
    async fn nothing_left(&mut self) -> lapin::Result<bool> {
        let options = BasicGetOptions { no_ack: false };
        let got = self
            .channel
            .basic_get(self.queue_name.as_str(), options)
            .await
            .fx::<Connect<RabbitMq>>()?;
        let left = messages_in(&self.channel, &self.queue_name).await?;
        let mut came = Vec::new();
        if let Some(Running { consumer, room }) = self.running.as_mut() {
            while let Some(Some(delivery)) = consumer.next().now_or_never() {
                came.push(delivery?);
            }
            *room = room.saturating_sub(came.len() as u64);
        }
        came.into_iter().for_each(|delivery| self.arrived(delivery));
        if let Some(message) = got {
            // It is no consumer's.
            self.begins = true;
            self.arrived(message.delivery);
            self.begins = true;
        }
        Ok(self.came.is_empty() && left == 0)
    }

    /// Ends the consumer, and keeps what it was sent until then.
    async fn cancel(&mut self) -> lapin::Result<()> {
        let Some(Running { mut consumer, .. }) = self.running.take() else {
            return Ok(());
        };
        let tag = consumer.tag();
        self.channel
            .basic_cancel(tag.as_str(), BasicCancelOptions::default())
            .await
            .fx::<Connect<RabbitMq>>()?;
        while let Some(delivery) = consumer.next().await {
            self.arrived(delivery?);
        }
        Ok(())
    }

    /// The ones that are to be written again are. No consumer runs.
    async fn write_left(&mut self) -> anyhow::Result<()> {
        let left = std::mem::take(&mut self.left);
        if left.is_empty() {
            return Ok(());
        }
        let kept = self.kept.into_iter().chain(self.last_given).min();
        let refused = write_again(&self.channel, &self.way, &left, kept).await?;
        self.written += (left.len() - refused.len()) as u64;
        self.refused |= self.leaves == Leaves::Written && !refused.is_empty();
        for tag in refused {
            self.held.back(tag);
            self.keep(tag);
        }
        Ok(())
    }

    /// It takes no more for now, and leaves what came and was not given: that
    /// goes back when it settles. After an error the channel is gone, and the
    /// broker has taken everything back.
    pub async fn pause(&mut self) -> anyhow::Result<Rest> {
        self.cancel().await?;
        while let Some(delivery) = self.came.pop_front() {
            self.leave(delivery);
        }
        let ready = messages_in(&self.channel, &self.queue_name).await?;
        Ok(Rest {
            given: self.given,
            all: ready + self.taken - self.written,
            whole: self.whole,
        })
    }

    /// What was left goes back to the queue, and the rest of [`Self::held`] is
    /// settled. It is paused.
    pub async fn settle(&mut self) -> anyhow::Result<()> {
        self.write_left().await?;
        self.held.settle(&self.channel, &self.queue_name).await?;
        Ok(())
    }

    /// Whether it may take all the others too, only for their order.
    fn may_take_all(&self) -> bool {
        let bytes = self.here * (self.bytes / self.taken.max(1));
        self.here <= TURNED_ROUND && bytes <= TURNED_ROUND_BYTES
    }

    /// Where it hands back what it took: a quorum queue puts that behind what
    /// was handed back before, and gives those before all others. So it takes
    /// them too, up to the first that never was out, and all go back in the
    /// order they had. It is paused before and after.
    pub async fn take_the_returned(&mut self) -> anyhow::Result<()> {
        if self.leaves != Leaves::Returned || !self.may_take_all() {
            return Ok(());
        }
        (self.most, self.until) = (u64::MAX, None);
        while self.was_out {
            let Some(delivery) = self.next_letter().await? else {
                break;
            };
            self.leave(delivery);
        }
        self.pause().await?;
        Ok(())
    }

    /// Where it writes again what it took: it takes the ones it did not come
    /// to and writes them again too. Then all have the order they had. It is
    /// settled before and after.
    pub async fn turn_round(&mut self) -> anyhow::Result<()> {
        if self.leaves != Leaves::Written || self.refused || !self.may_take_all() {
            return Ok(());
        }
        (self.most, self.until) = (u64::MAX, None);
        while let Some(delivery) = self.next_letter().await? {
            self.leave(delivery);
        }
        self.pause().await?;
        self.settle().await
    }

    /// Waits until the broker counts so many in the queue. Until it counts
    /// what was handed back it doesn't give it either.
    pub async fn until_counted(&self, at_least: u64) -> lapin::Result<bool> {
        until_counted(&self.channel, &self.queue_name, at_least).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_grows_with_what_was_given_and_keeps_to_its_bytes() {
        assert_eq!(window(0, 0), 16);
        assert_eq!(window(16, 300), 200);
        assert_eq!(window(900, 300), 900);
        assert_eq!(window(250_000, 300), 2_000);
        assert_eq!(window(250_000, 100_000), 41);
        assert_eq!(window(250_000, 8 * 1024 * 1024), 0);

        // What it took in small steps would go back in as many.
        let (mut given, mut consumers) = (0, 0);
        while given < 60_000 {
            given += window(given, if given == 0 { 0 } else { 300 });
            consumers += 1;
        }
        assert!(consumers < 40, "{consumers} consumers");
    }
}
