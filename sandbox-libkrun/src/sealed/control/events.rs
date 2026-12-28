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

/// What the parent reads after the release.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Page(SealEventPage),
    /// The boot owner's end record: the backend ended by itself with this
    /// code (0, or the workload's own). Every page before it was read.
    Ended(u8),
    /// The boot owner's typed end record: the memory watchdog ended the run
    /// (P42, macOS). Every page before it was read.
    MemoryOver(crate::sealed::limits::MemoryOver),
}

impl<S: AsyncRead + Unpin> Parent<S> {
    /// Every success delivers exactly one advancing R7 page, including explicit loss, or
    /// the end record. The caller must persist `next` AND the original retained events
    /// before publishing notices. `dropped > 0` is incomplete evidence. EOF/error is
    /// terminal, not an empty clean page. Consumes self so cancellation cannot retry
    /// partway through a length-prefixed frame.
    pub(crate) async fn next(mut self) -> Result<(Self, Next)> {
        // Idle is normal. Once a frame starts, bound the time to finish it. Only EOF is a
        // clean end; any other read error is not.
        let first = self.io.read_u8().await.map_err(|e| match e.kind() {
            std::io::ErrorKind::UnexpectedEof => Error::Disconnected,
            _ => Error::Protocol,
        })?;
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
        // Only EOF follows the end record.
        if self.ended {
            return Err(Error::Protocol);
        }
        match frame {
            Frame::Events(page) => {
                check_page(&page, &self.run, self.next)?;
                self.next = page.next;
                Ok((self, Next::Page(page)))
            }
            // Its end is our cursor: no page of the run is missing here.
            Frame::Ended { run, code, next } if run == self.run && next == self.next => {
                self.ended = true;
                Ok((self, Next::Ended(code)))
            }
            Frame::MemoryOver {
                run,
                next,
                footprint,
                limit,
            } if run == self.run && next == self.next => {
                self.ended = true;
                let over = crate::sealed::limits::MemoryOver { footprint, limit };
                Ok((self, Next::MemoryOver(over)))
            }
            _ => Err(Error::Protocol),
        }
    }

    /// [`Self::next`] that takes a page only.
    #[cfg(test)]
    pub(crate) async fn next_page(self) -> Result<(Self, SealEventPage)> {
        match self.next().await? {
            (parent, Next::Page(page)) => Ok((parent, page)),
            (_, Next::Ended(_) | Next::MemoryOver(_)) => Err(Error::Protocol),
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Released<S> {
    /// [`Self::forward_until`] a backend end that never comes: it returns only on a failure.
    #[cfg(test)]
    pub(crate) async fn forward(self) -> Result<()> {
        self.forward_until(std::future::pending()).await
    }

    /// No per-refusal transport queue. Subscribe first, then reconcile snapshots from zero
    /// (also covers install/release traffic). Only the network journal assigns sequences.
    /// `end` is the backend's own end: `Ok` for exit 0, [`Error::Ended`] with the
    /// workload's code. Then the last page and the end record go out, and this returns
    /// `end`'s result; any other end of the backend sends nothing more.
    pub(crate) async fn forward_until(self, end: impl Future<Output = Result<()>>) -> Result<()> {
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
        tokio::pin!(end);
        loop {
            after = send_from(&mut io, &run, &journal, after).await?;
            // Polled only between frames, so an end never cuts one.
            loop {
                tokio::select! {
                    biased;
                    result = io.read_u8() => return Err(if result.is_ok() { Error::Protocol } else { Error::Disconnected }),
                    // Before a due health check: the end is the backend's result, and
                    // `finish` checks the journal before any end record.
                    ended = &mut end => return finish(&mut io, &run, &journal, after, ended).await,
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

/// Sends the page after `after` when the journal has one; returns its end.
async fn send_from(
    io: &mut (impl AsyncWrite + Unpin),
    run: &SealRun,
    journal: &SealJournal,
    after: u64,
) -> Result<u64> {
    let page = journal.snapshot(run, after).map_err(|_| Error::Journal)?;
    if page.next == after {
        return Ok(after);
    }
    let next = page.next;
    bounded(Instant::now() + FRAME_TIME, send(io, &Frame::Events(page))).await?;
    Ok(next)
}

/// The backend ended by itself: for exit 0 or the workload's own code, the
/// last page, then, with the journal whole, the end record. Without the record
/// the manager holds no final page; the exit code stays the workload's.
pub(super) async fn finish(
    io: &mut (impl AsyncWrite + Unpin),
    run: &SealRun,
    journal: &SealJournal,
    after: u64,
    ended: Result<()>,
) -> Result<()> {
    let code = match &ended {
        Ok(()) => Some(0),
        Err(Error::Ended(Some(code))) => Some(code.get()),
        Err(Error::MemoryOver(_)) => None,
        Err(_) => return ended,
    };
    let recorded = async {
        let next = send_from(io, run, journal, after).await?;
        // A journal that lost a record after its last page holds no end in order.
        if !journal.is_healthy() {
            return Err(Error::Journal);
        }
        let record = match (&ended, code) {
            (Err(Error::MemoryOver(over)), _) => Frame::MemoryOver {
                run: run.clone(),
                next,
                footprint: over.footprint,
                limit: over.limit,
            },
            (_, code) => Frame::Ended {
                run: run.clone(),
                code: code.unwrap_or_default(),
                next,
            },
        };
        bounded(Instant::now() + FRAME_TIME, send(io, &record)).await
    };
    let Some(code) = code else {
        // The watchdog's end stays its own, recorded or not.
        let _ = recorded.await;
        return ended;
    };
    match recorded.await {
        Ok(()) => ended,
        Err(_) => Err(Error::Ended(std::num::NonZeroU8::new(code))),
    }
}
