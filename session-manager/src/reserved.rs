//! The metadata keys only their own functions write: the archive mark, the
//! settled mark, the snooze, the chat group, the read mark and the pin. Every
//! other writer refuses them (`create`, `ensure` when it creates,
//! `patch-meta`, `set-harness`) or keeps the stored value (`set-meta`,
//! [`crate::stored_keys`]), so a client holding an old copy changes none of
//! them by writing it back.

use crate::archive::ARCHIVED_AT_KEY;
use crate::error::SessionError;
use crate::groups::GROUP_KEY;
use crate::pins::PINNED_KEY;
use crate::read_marks::READ_AT_KEY;
use crate::settled::SETTLED_KEY;
use crate::snooze::SNOOZED_KEY;

/// Each key with the functions that write it.
const RESERVED: [(&str, &str); 6] = [
    (ARCHIVED_AT_KEY, "session::archive and session::unarchive"),
    (SETTLED_KEY, "session::settle and session::reopen"),
    (SNOOZED_KEY, "session::snooze and session::unsnooze"),
    (GROUP_KEY, "the session::groups functions"),
    (READ_AT_KEY, "session::mark-read and session::mark-unread"),
    (PINNED_KEY, "session::pin and session::unpin"),
];

#[cfg(test)]
pub fn keys() -> impl Iterator<Item = &'static str> {
    RESERVED.iter().map(|(key, _)| *key)
}

/// `session/invalid_request` when a write by another function names one.
pub fn refuse_write<'k>(keys: impl Iterator<Item = &'k str>) -> Result<(), SessionError> {
    for key in keys {
        if let Some((key, writers)) = RESERVED.iter().find(|(reserved, _)| *reserved == key) {
            return Err(SessionError::InvalidRequest(format!(
                "{key} is written by {writers}"
            )));
        }
    }
    Ok(())
}
