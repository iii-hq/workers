//! Reads that spend somebody else's quota: GitHub gives a person so many calls an
//! hour, for all their tools, and a cloud charges for each list of a bucket. A widget
//! makes them without a touch and for as long as it is on the screen, so they are held
//! back here. A touch isn't, and neither is observing.
//!
//! Which functions these are is said in one place, `iii-read-functions`, or by their
//! own worker (`spends_quota`). An answer of before is never given again: it would be
//! one more place with what the person has, and one more thing to judge anew.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use crate::widgets::broker::Key;

/// The same read, with the same arguments, again from the same opening of a widget.
const AGAIN: Duration = Duration::from_secs(60);
/// So many in [`WINDOW`] of one conversation, whichever of its widgets asks: what is
/// written anew, opened again or asked with other arguments counts here all the same.
const MOST: usize = 30;
const WINDOW: Duration = Duration::from_secs(5 * 60);

struct Read {
    id: u64,
    at: Instant,
    pass: String,
    key: Key,
}

/// The reads of the last [`WINDOW`], by conversation.
#[derive(Default)]
struct Reads {
    last: u64,
    of: HashMap<String, VecDeque<Read>>,
}

/// Why it has to wait, and for how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// It was read a moment ago.
    Same(Duration),
    /// The conversation had all of its reads.
    All(Duration),
}

#[derive(Default)]
pub struct Quota(Mutex<Reads>);

impl Quota {
    fn reads(&self) -> MutexGuard<'_, Reads> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts one read of `pass`, which is one opening of a widget, and gives its name
    /// for [`Quota::give_back`]. Each opening makes each read once, and from then on
    /// waits: a widget that opens with nothing to show helps nobody.
    pub fn take(&self, session_id: &str, pass: &str, key: &Key) -> Result<u64, Wait> {
        let mut reads = self.reads();
        reads.of.retain(|_, of| {
            of.retain(|read| read.at.elapsed() < WINDOW);
            !of.is_empty()
        });
        reads.last += 1;
        let id = reads.last;
        let of = reads.of.entry(session_id.to_string()).or_default();
        let mut same = of.iter().rev().filter(|r| r.pass == pass && r.key == *key);
        let left = same
            .next()
            .map(|read| AGAIN.saturating_sub(read.at.elapsed()));
        if let Some(left) = left.filter(|left| !left.is_zero()) {
            return Err(Wait::Same(left));
        }
        if of.len() >= MOST {
            let first = of.front().map_or(WINDOW, |read| read.at.elapsed());
            return Err(Wait::All(WINDOW.saturating_sub(first)));
        }
        of.push_back(Read {
            id,
            at: Instant::now(),
            pass: pass.to_string(),
            key: key.clone(),
        });
        Ok(id)
    }

    /// It didn't run, so nothing was spent.
    pub fn give_back(&self, session_id: &str, id: u64) {
        if let Some(of) = self.reads().of.get_mut(session_id) {
            of.retain(|read| read.id != id);
        }
    }
}
