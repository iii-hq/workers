//! The metadata keys a write of the whole map leaves as stored.
//!
//! `session::set-meta` replaces the metadata map. A client builds that map
//! from a copy it read earlier, so for a key that others write in the
//! meantime the map holds an old value, or none. These keys keep their stored
//! value, or their absence, whatever map is given; each has its own way to
//! change.

use crate::archive::ARCHIVED_AT_KEY;
use crate::groups::GROUP_KEY;
use crate::pins::PINNED_KEY;
use crate::read_marks::READ_AT_KEY;
use crate::settled::SETTLED_KEY;
use crate::snooze::SNOOZED_KEY;
use crate::types::JsonMap;

/// What a person keeps in a conversation's Context: a list that each of their
/// devices adds to and takes from, and that clients older than it don't know.
/// Written by `session::patch-meta`, with the map given to `session::create`
/// / `session::ensure`, and copied by `session::fork`.
pub const CONTEXT_KEPT_KEY: &str = "context_kept";

/// Every key `session::set-meta` keeps as stored: those that only their own
/// functions write ([`crate::reserved`]), and `context_kept`.
pub const STORED_KEYS: [&str; 7] = [
    ARCHIVED_AT_KEY,
    SETTLED_KEY,
    SNOOZED_KEY,
    GROUP_KEY,
    READ_AT_KEY,
    PINNED_KEY,
    CONTEXT_KEPT_KEY,
];

/// `next`, about to replace `stored`, with each of [`STORED_KEYS`] as it is
/// there: its value, or none.
pub fn keep_stored(stored: Option<&JsonMap>, next: &mut JsonMap) {
    for key in STORED_KEYS {
        match stored.and_then(|metadata| metadata.get(key)) {
            Some(value) => {
                next.insert(key.to_string(), value.clone());
            }
            None => {
                next.remove(key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: a key only its own functions write, missing here: a client's
    // old copy of the map would take it away.
    #[test]
    fn every_reserved_key_keeps_its_stored_value() {
        for key in crate::reserved::keys() {
            assert!(STORED_KEYS.contains(&key), "{key}");
        }
    }
}
