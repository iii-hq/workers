// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use crate::wire::SealHost;
use tokio::sync::broadcast::error::RecvError;

const FRAME_TIME: Duration = Duration::from_secs(5);

/// Account for *all* slots, including missing slots anywhere in the page. Do not recreate
/// events with record_refusal: that would assign different timestamps and sequence numbers.
fn check_page(page: &SealEventPage, expected: &SealRun, after: u64) -> Result<()> {
    if &page.run != expected || page.events.len() > HISTORY || page.next <= after {
        return Err(Error::Protocol);
    }
    if (page.next - after).checked_sub(page.events.len() as u64) != Some(page.dropped) {
        return Err(Error::Protocol);
    }
    let mut previous = after;
    for event in &page.events {
        if event.sequence <= previous
            || event.sequence > page.next
            || event.port == 0
            || SealHost::try_from(event.host.clone()).is_err()
        {
            return Err(Error::Protocol);
        }
        previous = event.sequence;
    }
    Ok(())
}

impl<S: AsyncRead + Unpin> Parent<S> {
    /// Every success delivers exactly one advancing R7 page, including explicit loss. The
    /// caller must persist `next` AND the original retained events before publishing notices.
    /// `dropped > 0` is incomplete evidence. EOF/error is terminal, not an empty clean page.
    /// Consumes self so cancellation cannot retry partway through a length-prefixed frame.
    pub(crate) async fn next_page(mut self) -> Result<(Self, SealEventPage)> {
        // Idle is normal. Once a frame starts, bound the time to finish it.
        let first = self.io.read_u8().await.map_err(|_| Error::Disconnected)?;
        let prefix = [first];
        // EOF inside a frame is a cut page, never a clean end of the stream.
        let frame = bounded(
            Instant::now() + FRAME_TIME,
            recv(&mut prefix.as_slice().chain(&mut self.io)),
        )
        .await
        .map_err(|e| match e {
            Error::Disconnected => Error::Protocol,
            e => e,
        })?;
        let Frame::Events(page) = frame else {
            return Err(Error::Protocol);
        };
        check_page(&page, &self.run, self.next)?;
        self.next = page.next;
        Ok((self, page))
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Released<S> {
    /// No per-refusal transport queue. Subscribe first, then reconcile snapshots from zero
    /// (also covers install/release traffic). Only the network journal assigns sequences.
    pub(crate) async fn forward(self) -> Result<()> {
        let Self {
            mut io,
            run,
            journal,
        } = self;
        let mut notices = journal.subscribe();
        let mut after = 0;
        // Journal poisoning/invalid records need not emit a notification. Observe health
        // even on an otherwise idle run; never report unknown loss as a guessed count.
        let mut health = tokio::time::interval(Duration::from_secs(1));
        health.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let page = journal.snapshot(&run, after).map_err(|_| Error::Journal)?;
            if page.next != after {
                let next = page.next;
                bounded(
                    Instant::now() + FRAME_TIME,
                    send(&mut io, &Frame::Events(page)),
                )
                .await?;
                after = next;
            }
            loop {
                tokio::select! {
                    biased;
                    result = io.read_u8() => return Err(if result.is_ok() { Error::Protocol } else { Error::Disconnected }),
                    _ = health.tick() => if !journal.is_healthy() { return Err(Error::Journal); },
                    notice = notices.recv() => match notice {
                        Ok(n) if n.event.sequence <= after => continue,
                        Ok(_) | Err(RecvError::Lagged(_)) => break,
                        Err(RecvError::Closed) => return Err(Error::Journal),
                    },
                }
            }
        }
    }
}
