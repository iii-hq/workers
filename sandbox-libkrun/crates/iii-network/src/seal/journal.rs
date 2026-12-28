// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! Volatile, single-run refusal history. Notices are hints; snapshots account for loss.

use std::collections::VecDeque;
use std::io;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealRun {
    pub vm_id: String,
    pub instance: u64,
    pub seal_id: String,
}

impl SealRun {
    fn is_valid(&self) -> bool {
        !self.vm_id.trim().is_empty()
            && self.instance != 0
            && self.seal_id.len() == 32
            && self
                .seal_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealEvent {
    pub sequence: u64,
    pub at_ms: u64,
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealBreach {
    pub run: SealRun,
    pub event: SealEvent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealEventPage {
    pub run: SealRun,
    pub events: Vec<SealEvent>,
    pub next: u64,
    pub dropped: u64,
}

fn canonical_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return ip.to_string() == host;
    }
    let last = host.rsplit('.').next().unwrap_or_default();
    !last.bytes().all(|b| b.is_ascii_digit())
        && !last
            .strip_prefix("0x")
            .is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

struct State {
    // Always a contiguous suffix ending at `next`, the inclusive high-water mark.
    events: VecDeque<SealEvent>,
    next: u64,
    healthy: bool,
}

pub struct SealJournal {
    run: SealRun,
    capacity: usize,
    state: Mutex<State>,
    notices: broadcast::Sender<SealBreach>,
}

impl SealJournal {
    pub fn new(run: SealRun, capacity: usize) -> io::Result<Self> {
        if !run.is_valid() || capacity == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid seal run or retention capacity",
            ));
        }
        let mut events = VecDeque::new();
        events
            .try_reserve_exact(capacity)
            .map_err(io::Error::other)?;
        // Live delivery need not duplicate the entire retained history.
        let (notices, _) = broadcast::channel(capacity.min(64));
        Ok(Self {
            run,
            capacity,
            state: Mutex::new(State {
                events,
                next: 0,
                healthy: true,
            }),
            notices,
        })
    }

    /// False permanently if a refusal could not be recorded faithfully.
    pub fn is_healthy(&self) -> bool {
        self.state.lock().is_ok_and(|state| state.healthy)
    }

    /// The policy supplies the canonical guest-visible host, not a dial address or URL.
    pub fn record_refusal(&self, host: &str, port: u16) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if !state.healthy {
            return;
        }
        let sequence = state.next.checked_add(1);
        let at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| u64::try_from(d.as_millis()).ok());
        let (Some(sequence), Some(at_ms), true) =
            (sequence, at_ms, port != 0 && canonical_host(host))
        else {
            state.healthy = false;
            return;
        };
        let event = SealEvent {
            sequence,
            at_ms,
            host: host.to_owned(),
            port,
        };
        if state.events.len() == self.capacity {
            state.events.pop_front();
        }
        state.events.push_back(event.clone());
        state.next = sequence;
        // Serialize publication with insertion and other publishers. No receivers is normal.
        let _ = self.notices.send(SealBreach {
            run: self.run.clone(),
            event,
        });
    }

    /// Subscribe first, snapshot second; discard notices at or below the page cursor.
    /// After a lagged notice, reconcile again using the last accounted-for cursor.
    pub fn subscribe(&self) -> broadcast::Receiver<SealBreach> {
        self.notices.subscribe()
    }

    pub fn snapshot(&self, run: &SealRun, after: u64) -> io::Result<SealEventPage> {
        if run != &self.run {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seal run mismatch",
            ));
        }
        let state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("seal journal poisoned"))?;
        if !state.healthy {
            return Err(io::Error::other("incomplete seal journal"));
        }
        let span = state.next.checked_sub(after).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "seal cursor exceeds high-water mark",
            )
        })?;
        // Only a prefix of the requested interval can be missing. This also handles MAX
        // without computing after + 1, including for a caller already caught up at MAX.
        let returned = span.min(state.events.len() as u64);
        let events = state
            .events
            .range(state.events.len() - returned as usize..)
            .cloned()
            .collect();
        Ok(SealEventPage {
            run: self.run.clone(),
            events,
            next: state.next,
            dropped: span - returned,
        })
    }
}

#[cfg(test)]
mod tests;
