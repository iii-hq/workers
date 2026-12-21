//! `used_by.conversations` (harness-hub D131): how many conversations ran
//! their last turn on an account, and how many turns run on it now,
//! mirrored from the turn records as this process, their only writer, reads
//! and writes them. The redrive's full read at boot fills it; until then
//! only the turns written since count.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use crate::types::turn::TurnRecord;

#[derive(Default)]
struct Book {
    /// Session id to the account its last turn ran on.
    last: BTreeMap<String, String>,
    /// Session id to the account its turn under way runs on, sub-agents'
    /// included; `None` for one with no such turn (so an older record never
    /// says otherwise).
    running: BTreeMap<String, Option<String>>,
    filled: bool,
}

static BOOK: Mutex<Book> = Mutex::new(Book {
    last: BTreeMap::new(),
    running: BTreeMap::new(),
    filled: false,
});

fn book() -> MutexGuard<'static, Book> {
    BOOK.lock().unwrap_or_else(|p| p.into_inner())
}

/// The account a record counts for. A sub-agent runs on its parent's: only
/// the conversation a person sees counts.
fn account_of(record: &TurnRecord) -> Option<&str> {
    (record.depth == 0).then_some(record.account.as_ref()?.id.as_str())
}

/// The account a turn that hasn't ended runs on.
fn runs_on(record: &TurnRecord) -> Option<String> {
    let account = record.account.as_ref()?;
    (!record.status.is_terminal()).then(|| account.id.clone())
}

impl Book {
    /// Every record, read at boot. A turn written meanwhile is newer.
    fn fill(&mut self, records: &[TurnRecord]) {
        if std::mem::replace(&mut self.filled, true) {
            return;
        }
        for record in records {
            self.running
                .entry(record.session_id.clone())
                .or_insert_with(|| runs_on(record));
            if let Some(account) = account_of(record) {
                self.last
                    .entry(record.session_id.clone())
                    .or_insert_with(|| account.to_string());
            }
        }
    }

    fn note(&mut self, record: &TurnRecord) {
        self.running
            .insert(record.session_id.clone(), runs_on(record));
        match account_of(record) {
            Some(account) => {
                self.last
                    .insert(record.session_id.clone(), account.to_string());
            }
            None => {
                self.last.remove(&record.session_id);
            }
        }
    }

    fn counts(&self) -> BTreeMap<String, u64> {
        let mut counts = BTreeMap::new();
        for account in self.last.values() {
            *counts.entry(account.clone()).or_insert(0) += 1;
        }
        counts
    }

    fn running_on(&self, account: &str) -> usize {
        self.running
            .values()
            .filter(|on| on.as_deref() == Some(account))
            .count()
    }
}

/// Every turn record was read ([`crate::inflight::read_all_turns`]).
pub(crate) fn fill(records: &[TurnRecord]) {
    book().fill(records);
}

/// A turn record was written.
pub(crate) fn note(record: &TurnRecord) {
    book().note(record);
}

/// A session's turn record was deleted.
pub(crate) fn forget(session_id: &str) {
    let mut book = book();
    book.last.remove(session_id);
    book.running.remove(session_id);
}

/// Whether the turns of before this process are counted.
pub(super) fn filled() -> bool {
    book().filled
}

/// The conversations and sub-agents with a turn that hasn't ended on
/// `account`.
pub(super) fn running_on(account: &str) -> usize {
    book().running_on(account)
}

/// Conversations per account id.
pub(super) fn counts() -> BTreeMap<String, u64> {
    book().counts()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn record(session: &str, depth: u32, account: Option<&str>) -> TurnRecord {
        serde_json::from_value(json!({
            "turn_id": "t_1", "session_id": session, "status": "completed",
            "step": 0, "turn_count": 0, "depth": depth,
            "account": account.map(|id| json!({ "id": id, "source": "global" })),
            "options": { "model": "m", "max_turns": 16 },
            "created_at": 1, "updated_at": 1,
        }))
        .unwrap()
    }

    // Prevents: an old record counting over a newer turn, sub-agents counted
    // beside their conversation, or one that left Claude Code still counted.
    #[test]
    fn each_conversation_counts_for_the_account_of_its_last_turn() {
        let mut book = Book::default();
        book.note(&record("s1", 0, Some("studio")));
        book.fill(&[
            record("s1", 0, Some("personal")),
            record("s2", 0, Some("personal")),
            record("s3", 1, Some("personal")),
            record("s4", 0, None),
        ]);
        let expected = |pairs: &[(&str, u64)]| -> BTreeMap<String, u64> {
            pairs.iter().map(|(id, n)| (id.to_string(), *n)).collect()
        };
        assert_eq!(book.counts(), expected(&[("personal", 1), ("studio", 1)]));
        book.note(&record("s2", 0, None));
        book.fill(&[record("s2", 0, Some("personal"))]);
        assert_eq!(book.counts(), expected(&[("studio", 1)]));
    }

    // Prevents: an account's folder deleted under a turn, a sub-agent's
    // included, or kept for one that ended.
    #[test]
    fn a_turn_runs_on_its_account_until_it_ends() {
        let turn = |session: &str, status: &str| {
            let mut turn = record(session, 1, Some("studio"));
            turn.status = serde_json::from_value(json!(status)).unwrap();
            turn
        };
        let mut book = Book::default();
        book.note(&turn("s1", "completed"));
        book.fill(&[turn("s1", "running"), turn("s2", "awaiting_functions")]);
        assert_eq!(book.running_on("studio"), 1);
        assert_eq!(book.running_on("personal"), 0);
        book.note(&turn("s1", "running"));
        assert_eq!(book.running_on("studio"), 2);
        for ended in ["completed", "cancelled", "failed"] {
            book.note(&turn("s2", ended));
            assert_eq!(book.running_on("studio"), 1, "{ended}");
        }
    }
}
