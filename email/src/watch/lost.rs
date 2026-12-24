//! Messages a folder's looks could not fetch. One is passed over only when
//! another one could be read in the same look, each time: while the server
//! sends no mail at all, that says nothing about the message.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// How often a message may fail while another one can be read.
const MAX_LOST: u32 = 3;

/// The folder's `UIDVALIDITY` and the message's UID.
pub type Key = (Option<u32>, u32);

/// How often each message failed while another one could be read. `0` for one
/// that only failed otherwise.
#[derive(Debug, Default)]
pub struct Lost(Mutex<BTreeMap<Key, u32>>);

impl Lost {
    fn times(&self) -> MutexGuard<'_, BTreeMap<Key, u32>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn failed(&self, message: Key, other_read: bool) {
        *self.times().entry(message).or_default() += u32::from(other_read);
    }

    pub fn read(&self, message: Key) {
        self.times().remove(&message);
    }

    pub fn has_failed(&self, message: Key) -> bool {
        self.times().contains_key(&message)
    }

    pub fn given_up(&self, message: Key) -> bool {
        self.times().get(&message).is_some_and(|n| *n >= MAX_LOST)
    }
}
