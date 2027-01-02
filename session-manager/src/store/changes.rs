//! Which sessions changed, in the order they last did: what
//! `session::changes` answers from.
//!
//! Kept in memory only. A new store (a restart, another `data_dir`) starts a
//! new log under a new id, and a cursor of the old one is no longer
//! understood: its holder reads everything anew.

use std::collections::{BTreeMap, HashMap};

/// Sessions remembered. Past that, whoever last looked before the oldest of
/// them changed can't be told what it missed.
const MAX_SESSIONS: usize = 1_000;

pub(super) struct ChangeLog {
    /// Names this log: a number alone could be one of an earlier log.
    id: String,
    last: u64,
    /// The number of each session's latest change, both ways round.
    by_session: HashMap<String, u64>,
    by_number: BTreeMap<u64, String>,
    /// The highest number that is no longer remembered.
    forgotten: u64,
}

impl ChangeLog {
    pub(super) fn new() -> Self {
        Self {
            id: uuid::Uuid::new_v4().simple().to_string(),
            last: 0,
            by_session: HashMap::new(),
            by_number: BTreeMap::new(),
            forgotten: 0,
        }
    }

    /// `session_id` was written or deleted. Called after the write, under the
    /// lock the write was made under: who reads a session that a cursor
    /// covers sees that write.
    pub(super) fn changed(&mut self, session_id: &str) {
        self.last += 1;
        if let Some(before) = self.by_session.insert(session_id.to_string(), self.last) {
            self.by_number.remove(&before);
        }
        self.by_number.insert(self.last, session_id.to_string());
        if self.by_number.len() > MAX_SESSIONS
            && let Some((number, session_id)) = self.by_number.pop_first()
        {
            self.by_session.remove(&session_id);
            self.forgotten = number;
        }
    }

    pub(super) fn cursor(&self) -> String {
        format!("{}.{}", self.id, self.last)
    }

    /// The sessions changed after `cursor`, longest ago first. `None` when
    /// this log can't tell: not its cursor, or from too long ago.
    pub(super) fn since(&self, cursor: &str) -> Option<Vec<String>> {
        let (id, number) = cursor.rsplit_once('.')?;
        let number: u64 = number.parse().ok()?;
        if id != self.id || number < self.forgotten || number > self.last {
            return None;
        }
        Some(
            self.by_number
                .range(number + 1..)
                .map(|(_, session_id)| session_id.clone())
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_named_once_where_it_last_changed() {
        let mut log = ChangeLog::new();
        let start = log.cursor();
        for id in ["a", "b", "a", "c"] {
            log.changed(id);
        }
        assert_eq!(log.since(&start).unwrap(), ["b", "a", "c"]);

        let now = log.cursor();
        assert_eq!(log.since(&now).unwrap(), Vec::<String>::new());
        log.changed("b");
        assert_eq!(log.since(&now).unwrap(), ["b"]);
    }

    #[test]
    fn a_cursor_of_another_log_or_nonsense_is_not_understood() {
        let mut log = ChangeLog::new();
        log.changed("a");
        let mut other = ChangeLog::new();
        other.changed("a");
        assert_eq!(log.since(&other.cursor()), None);
        let ahead = format!("{}.2", log.id);
        for cursor in ["", "7", ".", "x.y", &ahead, &format!("{}.-1", log.id)] {
            assert_eq!(log.since(cursor), None, "{cursor:?}");
        }
    }

    #[test]
    fn what_was_forgotten_is_never_passed_over_in_silence() {
        let mut log = ChangeLog::new();
        let start = log.cursor();
        log.changed("s0");
        let after_first = log.cursor();
        for n in 1..MAX_SESSIONS {
            log.changed(&format!("s{n}"));
        }
        assert_eq!(log.since(&start).unwrap().len(), MAX_SESSIONS);

        // One more session pushes out the one that changed longest ago.
        log.changed("new");
        assert_eq!(log.since(&start), None);
        assert_eq!(log.since(&after_first).unwrap().len(), MAX_SESSIONS);
        assert_eq!(log.by_session.len(), MAX_SESSIONS);

        // The same chat over and over pushes nobody out.
        for _ in 0..2 * MAX_SESSIONS {
            log.changed("new");
        }
        assert_eq!(log.since(&after_first).unwrap().len(), MAX_SESSIONS);
    }
}
