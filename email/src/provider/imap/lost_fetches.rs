//! Messages whose fetch ends the session. A server that drops the connection
//! on one message, answers with a line the client cannot parse, or does not
//! answer would do so again on every reconnect, since the listener resumes at
//! that same message: after [`MAX_LOST_FETCHES`] sessions the listener passes
//! over it, and until a fetch succeeds each reconnect waits longer, up to the
//! backoff's cap.

use std::sync::{Mutex, MutexGuard, PoisonError};

use super::resume::Place;

/// Sessions in a row that may end on one message before it is passed over.
pub const MAX_LOST_FETCHES: u32 = 3;

/// What the sessions of one listener lost, kept by its supervisor across
/// reconnects.
#[derive(Debug, Default)]
pub struct LostFetches {
    lost: Mutex<Lost>,
}

#[derive(Debug, Default)]
struct Lost {
    /// The message the last session ended on: its folder, `UIDVALIDITY` and
    /// UID.
    message: Option<(Place, Option<u32>, u32)>,
    /// How many sessions in a row ended on it.
    times: u32,
    /// How many sessions in a row ended on any message.
    sessions: u32,
}

impl LostFetches {
    fn lock(&self) -> MutexGuard<'_, Lost> {
        self.lost.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The session ended while fetching this message.
    pub fn lost(&self, place: &Place, uid_validity: Option<u32>, uid: u32) {
        let message = Some((place.clone(), uid_validity, uid));
        let mut lost = self.lock();
        if lost.message != message {
            lost.message = message;
            lost.times = 0;
        }
        lost.times = lost.times.saturating_add(1);
        lost.sessions = lost.sessions.saturating_add(1);
    }

    /// Whether this message ended [`MAX_LOST_FETCHES`] sessions in a row.
    pub fn given_up(&self, place: &Place, uid_validity: Option<u32>, uid: u32) -> bool {
        let lost = self.lock();
        lost.times >= MAX_LOST_FETCHES
            && lost
                .message
                .as_ref()
                .is_some_and(|(at, validity, lost_uid)| {
                    at == place && *validity == uid_validity && *lost_uid == uid
                })
    }

    /// A fetch succeeded: the folder can be read again.
    pub fn fetched(&self) {
        *self.lock() = Lost::default();
    }

    /// How many sessions in a row ended on a fetch, for the reconnect backoff.
    pub fn sessions(&self) -> u32 {
        self.lock().sessions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(folder: &str) -> Place {
        Place {
            account: "support".into(),
            host: "imap.example.com".into(),
            port: 993,
            login: "help".into(),
            folder: folder.into(),
        }
    }

    #[test]
    fn only_the_message_that_ended_three_sessions_in_a_row_is_given_up() {
        let inbox = place("INBOX");
        let fetches = LostFetches::default();
        for _ in 0..MAX_LOST_FETCHES {
            assert!(!fetches.given_up(&inbox, Some(7), 42));
            fetches.lost(&inbox, Some(7), 42);
        }
        assert!(fetches.given_up(&inbox, Some(7), 42));
        assert!(!fetches.given_up(&inbox, Some(7), 43), "another message");
        assert!(
            !fetches.given_up(&inbox, Some(8), 42),
            "another UIDVALIDITY"
        );
        assert!(!fetches.given_up(&place("Archive"), Some(7), 42));

        // The next bad message has tries of its own, while the waits between
        // reconnects keep growing.
        fetches.lost(&inbox, Some(7), 43);
        assert!(!fetches.given_up(&inbox, Some(7), 43));
        assert_eq!(fetches.sessions(), MAX_LOST_FETCHES + 1);
    }

    #[test]
    fn a_fetch_that_succeeds_starts_the_count_over() {
        let inbox = place("INBOX");
        let fetches = LostFetches::default();
        fetches.lost(&inbox, Some(7), 42);
        fetches.lost(&inbox, Some(7), 42);
        fetches.fetched();
        assert_eq!(fetches.sessions(), 0);
        fetches.lost(&inbox, Some(7), 42);
        assert!(!fetches.given_up(&inbox, Some(7), 42));
    }
}
