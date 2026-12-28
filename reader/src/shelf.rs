//! The texts, and the reads under way: never two reads of one link at the same time, and a read goes on when the one
//! who asked has stopped waiting.
//!
//! Everything is in memory, under a hash of its link. It goes when its time is up, or when the shelf is full: then the
//! oldest goes first.
use std::collections::{BTreeMap, HashMap};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared, ready};
use sha2::{Digest, Sha256};
use tokio::time::Instant;

use crate::failure::Failure;
use crate::read::{Found, Outcome};

/// All texts together.
const ROOM: usize = 64 * 1024 * 1024;

/// What an entry weighs besides its text, so that a great many passes fill the shelf too.
const ENTRY: usize = 1024;

/// The longest text that fits.
pub const MOST_TEXT_BYTES: usize = ROOM - ENTRY;

/// How long the end of a read that nobody waited for counts as news. A call that asked for a fresh read and was told
/// to call again gets it, and not another read; and a failure is told once instead of being run into again.
const NEWS: Duration = Duration::from_secs(120);

pub type Key = [u8; 32];

/// `headers` can change what the site answers. The browser's name isn't one of them.
pub fn key_of(url: &str, headers: &BTreeMap<String, String>) -> Key {
    let mut hash = Sha256::new();
    hash.update(url);
    for name in ["accept", "accept-language"] {
        let own = headers
            .iter()
            .find(|(own, _)| own.eq_ignore_ascii_case(name));
        // No address has a line break in it.
        hash.update("\n");
        hash.update(own.map_or("", |(_, value)| value));
    }
    hash.finalize().into()
}

type Flight = Shared<BoxFuture<'static, Outcome>>;

pub struct Shelf {
    inner: Mutex<Inner>,
    room: usize,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<Key, Entry>,
    /// How many reads there were, so that each has a number.
    reads: u64,
}

struct Entry {
    number: u64,
    state: State,
}

enum State {
    UnderWay(Flight),
    Over(Kept),
}

struct Kept {
    outcome: Outcome,
    at: Instant,
    until: Instant,
    handed_out: bool,
}

/// A place at a read, under way or over.
pub struct Asked {
    pub key: Key,
    number: u64,
    pub outcome: Flight,
}

impl Default for Shelf {
    fn default() -> Self {
        Self::with_room(ROOM)
    }
}

impl Shelf {
    fn with_room(room: usize) -> Self {
        Self {
            inner: Mutex::default(),
            room,
        }
    }

    /// Joins the read under way for `key`, takes what is kept, or starts `work`. `fresh` doesn't take a text somebody
    /// has had already.
    pub fn ask<W>(
        self: &Arc<Self>,
        key: Key,
        fresh: bool,
        keep: Duration,
        work: impl FnOnce() -> W,
    ) -> Asked
    where
        W: Future<Output = Outcome> + Send + 'static,
    {
        let mut inner = self.lock();
        if let Some(entry) = inner.entries.get(&key)
            && let Some(outcome) = entry.answer(fresh)
        {
            return Asked {
                key,
                number: entry.number,
                outcome,
            };
        }
        inner.reads += 1;
        let number = inner.reads;
        let (shelf, work) = (self.clone(), work());
        // It waits for the lock before it puts anything here, so its entry is there by then.
        let task = tokio::spawn(async move {
            let outcome = AssertUnwindSafe(work)
                .catch_unwind()
                .await
                .unwrap_or_else(|_| Err(Failure::internal()));
            shelf.put(key, number, outcome.clone(), keep);
            outcome
        });
        let outcome = async move { task.await.unwrap_or_else(|_| Err(Failure::internal())) }
            .boxed()
            .shared();
        inner.entries.insert(
            key,
            Entry {
                number,
                state: State::UnderWay(outcome.clone()),
            },
        );
        Asked {
            key,
            number,
            outcome,
        }
    }

    /// Somebody got the outcome: a text is no news any more, and a failure goes, so that the next call starts anew.
    pub fn handed_out(&self, asked: &Asked) {
        let mut inner = self.lock();
        let Some(entry) = inner.entries.get_mut(&asked.key) else {
            return;
        };
        if entry.number != asked.number {
            return;
        }
        if let State::Over(kept) = &mut entry.state {
            kept.handed_out = true;
            if kept.outcome.is_err() {
                inner.entries.remove(&asked.key);
            }
        }
    }

    fn put(self: &Arc<Self>, key: Key, number: u64, outcome: Outcome, keep: Duration) {
        let at = Instant::now();
        let until = at
            + match &outcome {
                Ok(Found::Text(_)) => keep,
                // There may be a file behind it soon.
                Ok(Found::Pass) => keep.min(NEWS),
                Err(_) => NEWS,
            };
        {
            let mut inner = self.lock();
            let Some(entry) = inner
                .entries
                .get_mut(&key)
                .filter(|entry| entry.number == number)
            else {
                return;
            };
            entry.state = State::Over(Kept {
                outcome,
                at,
                until,
                handed_out: false,
            });
            inner.make_room(self.room);
        }
        let shelf = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep_until(until).await;
            if let Some(shelf) = shelf.upgrade() {
                shelf.lock().entries.retain(|_, entry| !entry.is_past());
            }
        });
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Inner {
    fn make_room(&mut self, room: usize) {
        let mut taken: usize = self.entries.values().map(Entry::weight).sum();
        while taken > room {
            let oldest = self
                .entries
                .iter()
                .filter_map(|(key, entry)| match &entry.state {
                    State::Over(kept) => Some((kept.at, entry.number, *key)),
                    State::UnderWay(_) => None,
                })
                .min();
            let Some(gone) = oldest.and_then(|(_, _, key)| self.entries.remove(&key)) else {
                return;
            };
            taken -= gone.weight();
        }
    }
}

impl Entry {
    /// `None`: this link has to be read.
    fn answer(&self, fresh: bool) -> Option<Flight> {
        match &self.state {
            State::UnderWay(outcome) => Some(outcome.clone()),
            State::Over(kept) => {
                let is_news = !kept.handed_out && kept.at.elapsed() < NEWS;
                (!self.is_past() && (!fresh || is_news))
                    .then(|| ready(kept.outcome.clone()).boxed().shared())
            }
        }
    }

    fn is_past(&self) -> bool {
        matches!(&self.state, State::Over(kept) if kept.until <= Instant::now())
    }

    fn weight(&self) -> usize {
        match &self.state {
            State::Over(Kept {
                outcome: Ok(Found::Text(read)),
                ..
            }) => ENTRY + read.markdown.len(),
            State::Over(_) => ENTRY,
            State::UnderWay(_) => 0,
        }
    }
}

#[cfg(test)]
mod tests;
