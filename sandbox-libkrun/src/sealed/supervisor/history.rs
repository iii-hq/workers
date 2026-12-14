// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::collections::VecDeque;

use super::*;
use crate::wire::SealEvent;

const RETAIN: usize = 128;

pub(super) struct History {
    receipt: WorkerStartSealedResponse,
    events: VecDeque<SealEvent>,
    next: u64,
}

impl History {
    pub(super) fn new(receipt: WorkerStartSealedResponse) -> Self {
        Self {
            receipt,
            events: VecDeque::with_capacity(RETAIN),
            next: 0,
        }
    }

    pub(super) fn confirm(
        &self,
        expected: &SealRun,
        selected: SealBoundary,
    ) -> Result<WorkerStartSealedResponse> {
        if &self.receipt.run != expected || self.receipt.boundary != selected {
            return Err(Error::Mismatch);
        }
        Ok(self.receipt.clone())
    }

    /// Parent::next_page validated this interval, including run, ordering and loss. Keep
    /// original sequences (which need NOT be contiguous), relative to the child, not us.
    pub(super) fn ingest(
        &mut self,
        page: journal::SealEventPage,
        notices: &broadcast::Sender<WorkerSealBreach>,
    ) -> Result<()> {
        let events: Vec<_> = page
            .events
            .into_iter()
            .map(SealEvent::try_from)
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| control::Error::Protocol)?;
        for event in &events {
            if self.events.len() == RETAIN {
                self.events.pop_front();
            }
            self.events.push_back(event.clone());
        }
        self.next = page.next;
        for event in events {
            let _ = notices.send(WorkerSealBreach {
                run: self.receipt.run.clone(),
                event,
            });
        }
        Ok(())
    }

    pub(super) fn snapshot(
        &self,
        expected: &SealRun,
        after: u64,
    ) -> Result<WorkerSealEventsResponse> {
        if &self.receipt.run != expected {
            return Err(Error::Mismatch);
        }
        let span = self.next.checked_sub(after).ok_or(Error::Cursor)?;
        let events: Vec<_> = self
            .events
            .iter()
            .filter(|e| e.sequence.get() > after)
            .cloned()
            .collect();
        let dropped = span
            .checked_sub(events.len() as u64)
            .ok_or(control::Error::Journal)?;
        Ok(WorkerSealEventsResponse {
            run: self.receipt.run.clone(),
            events,
            next: self.next,
            dropped,
        })
    }
}
