//! Takes a queue's messages from its head to look at them, without settling
//! them.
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
use lapin::{Channel, Consumer, message::Delivery, options::*, types::FieldTable};
use tokio::time::Instant;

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

/// Nothing came for so long: there may be no more, and the broker is asked.
const QUIET: Duration = Duration::from_millis(20);

/// As [`QUIET`], once as many came as there were at first.
const BRIEF: Duration = Duration::from_millis(2);

/// How many messages the broker counts in a queue.
pub async fn messages_in(channel: &Channel, queue_name: &str) -> lapin::Result<u64> {
    let options = QueueDeclareOptions {
        passive: true,
        ..Default::default()
    };
    let queue = channel
        .queue_declare(queue_name, options, FieldTable::default())
        .await?;
    Ok(u64::from(queue.message_count()))
}

pub struct Taker {
    channel: Channel,
    queue_name: String,
    /// It gives no more than so many.
    most: u64,
    /// It gives none after this.
    until: Option<Instant>,
    /// How many there were at first.
    here: u64,
    consumer: Option<Consumer>,
    /// So many more the consumer may be sent.
    room: u64,
    /// The ones that came and were not given.
    came: VecDeque<Delivery>,
    given: u64,
    /// The bytes of the largest that came.
    largest: u64,
    /// It gave all there were.
    whole: bool,
}

/// What is left to do when a [`Taker`] is done.
pub struct Rest {
    /// The ones it took and did not give.
    pub taken: Vec<Delivery>,
    /// How many it gave.
    pub given: u64,
    /// How many are in the queue that it did not take, when it ended before
    /// the queue did; `None` when the queue was empty at the end.
    pub beyond: Option<u64>,
}

impl Taker {
    pub fn new(
        channel: Channel,
        queue_name: String,
        here: u64,
        most: u64,
        until: Option<Instant>,
    ) -> Self {
        Self {
            channel,
            queue_name,
            most,
            until,
            here,
            consumer: None,
            room: 0,
            came: VecDeque::new(),
            given: 0,
            largest: 0,
            whole: false,
        }
    }

    /// The next one; `None` at the end of the queue, after `most`, or when the
    /// time is over.
    pub async fn next(&mut self) -> lapin::Result<Option<Delivery>> {
        loop {
            let late = self.until.is_some_and(|until| Instant::now() >= until);
            if self.whole || self.given >= self.most || late {
                return Ok(None);
            }
            if let Some(delivery) = self.came.pop_front() {
                self.given += 1;
                return Ok(Some(delivery));
            }
            if self.room == 0 {
                self.renew().await?;
                continue;
            }
            let Some(consumer) = self.consumer.as_mut() else {
                self.room = 0;
                continue;
            };
            let wait = match self.given < self.here {
                true => QUIET,
                false => BRIEF,
            };
            match tokio::time::timeout(wait, consumer.next()).await {
                Ok(Some(delivery)) => {
                    self.arrived(delivery?);
                    self.room -= 1;
                    // Much larger than the ones before it: no more like this one.
                    if self.largest * self.room > 2 * WINDOW_BYTES {
                        self.cancel().await?;
                    }
                }
                // The broker ended it. If the queue is gone the next one says so.
                Ok(None) => {
                    self.consumer = None;
                    self.room = 0;
                }
                Err(_) => self.whole = self.nothing_left().await?,
            }
        }
    }

    fn arrived(&mut self, delivery: Delivery) {
        self.largest = self.largest.max(delivery.data.len() as u64).max(1);
        self.came.push_back(delivery);
    }

    /// One consumer after another, each with room for a window more.
    async fn renew(&mut self) -> lapin::Result<()> {
        self.cancel().await?;
        if !self.came.is_empty() {
            return Ok(());
        }
        let window = window(self.given, self.largest)
            .min(self.most - self.given)
            .max(1);
        self.channel
            .basic_qos(window as u16, BasicQosOptions::default())
            .await?;
        self.consumer = Some(
            self.channel
                .basic_consume(
                    self.queue_name.as_str(),
                    "",
                    BasicConsumeOptions::default(),
                    FieldTable::default(),
                )
                .await?,
        );
        self.room = window;
        Ok(())
    }

    /// Whether the queue has no more. What it sent before it said so can still
    /// be on its way in the broker, and is here once that answers again.
    async fn nothing_left(&mut self) -> lapin::Result<bool> {
        let options = BasicGetOptions { no_ack: false };
        let got = self
            .channel
            .basic_get(self.queue_name.as_str(), options)
            .await?;
        let left = messages_in(&self.channel, &self.queue_name).await?;
        let mut came = Vec::new();
        if let Some(consumer) = self.consumer.as_mut() {
            while let Some(Some(delivery)) = consumer.next().now_or_never() {
                came.push(delivery?);
            }
        }
        came.extend(got.map(|message| message.delivery));
        self.room = self.room.saturating_sub(came.len() as u64);
        came.into_iter().for_each(|delivery| self.arrived(delivery));
        Ok(self.came.is_empty() && left == 0)
    }

    /// Ends the consumer, and keeps what it was sent until then.
    async fn cancel(&mut self) -> lapin::Result<()> {
        self.room = 0;
        let Some(mut consumer) = self.consumer.take() else {
            return Ok(());
        };
        let tag = consumer.tag();
        self.channel
            .basic_cancel(tag.as_str(), BasicCancelOptions::default())
            .await?;
        while let Some(delivery) = consumer.next().await {
            self.arrived(delivery?);
        }
        Ok(())
    }

    /// No more is taken, so that what goes back to the queue stays there. After
    /// an error the channel is gone, and the broker has taken everything back.
    pub async fn stop(mut self) -> lapin::Result<Rest> {
        self.cancel().await?;
        let beyond = match self.whole {
            true => None,
            false => {
                Some(self.came.len() as u64 + messages_in(&self.channel, &self.queue_name).await?)
            }
        };
        Ok(Rest {
            taken: self.came.into(),
            given: self.given,
            beyond,
        })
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
