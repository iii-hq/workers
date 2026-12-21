//! Which account each conversation runs on, from the turn records the
//! harness keeps: iii's own ([`TurnRecord`]) and other harnesses'
//! ([`ExtTurnRecord`]).
//!
//! It answers `used_by.conversations`, and keeps an account's folder from
//! being deleted under a turn: [`reserve`] and the turns that start see each
//! other, whichever comes first ([`being_removed`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use iii_sdk::IIIClient;
use serde_json::Value;

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::ExtTurnRecord;
use crate::types::turn::TurnRecord;

/// Whose turn a record is: a conversation that changed harness may have
/// one of each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Iii,
    Foreign,
}

type Key = (Kind, String);

/// A turn record, in what counts here.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Turn {
    key: Key,
    account: Option<String>,
    /// One a person sees. A sub-agent runs on its parent's account: only
    /// the conversation counts.
    conversation: bool,
    /// Its Claude Code may run, now or when its next step comes. `None`:
    /// the record doesn't parse here (another version of the harness wrote
    /// it), and Claude Code goes on without the harness.
    running: Option<bool>,
    at_ms: i64,
}

impl Turn {
    /// The turn of a stored `record` that doesn't parse here.
    pub(crate) fn unparsed(kind: Kind, session_id: &str, record: &Value) -> Self {
        let account = record.pointer("/account/id").and_then(Value::as_str);
        Self {
            key: (kind, session_id.to_string()),
            account: account.map(str::to_string),
            conversation: false,
            running: None,
            at_ms: 0,
        }
    }
}

impl From<&TurnRecord> for Turn {
    fn from(record: &TurnRecord) -> Self {
        Self {
            key: (Kind::Iii, record.session_id.clone()),
            account: record.account.as_ref().map(|account| account.id.clone()),
            conversation: record.depth == 0,
            running: Some(!record.status.is_terminal() || record.awaits_step()),
            at_ms: record.updated_at,
        }
    }
}

impl From<&ExtTurnRecord> for Turn {
    fn from(record: &ExtTurnRecord) -> Self {
        let last = [record.last_report_at, record.ended_at];
        Self {
            key: (Kind::Foreign, record.session_id.clone()),
            account: record.account.as_ref().map(|account| account.id.clone()),
            conversation: record.parent_session_id.is_none(),
            running: Some(!record.status.is_terminal()),
            at_ms: last.into_iter().flatten().fold(record.started_at, i64::max),
        }
    }
}

#[derive(Default)]
struct Book {
    turns: BTreeMap<Key, Turn>,
    /// The kinds whose stored records are all in `turns`.
    read: BTreeSet<Kind>,
    /// Written or deleted while their kind isn't read: what a read under
    /// way has of them may be older.
    touched: BTreeSet<Key>,
    /// How many writes may or may not have landed: a read under way since
    /// before one proves nothing.
    doubts: u64,
    /// The accounts whose folder is being deleted.
    removing: BTreeMap<String, u32>,
}

impl Book {
    fn note(&mut self, turn: Turn) {
        self.touch(&turn.key);
        self.turns.insert(turn.key.clone(), turn);
    }

    fn forget(&mut self, key: &Key) {
        self.touch(key);
        self.turns.remove(key);
    }

    fn touch(&mut self, key: &Key) {
        if !self.read.contains(&key.0) {
            self.touched.insert(key.clone());
        }
    }

    fn doubt(&mut self, key: &Key) {
        self.doubts += 1;
        self.turns.remove(key);
        self.touched.remove(key);
        self.read.remove(&key.0);
    }

    /// Every stored record of `kind`, read since `doubts` was `asked`.
    fn fill(&mut self, kind: Kind, turns: impl Iterator<Item = Turn>, asked: u64) {
        if self.read.contains(&kind) || self.doubts != asked {
            return;
        }
        let touched = std::mem::take(&mut self.touched);
        self.turns
            .retain(|key, _| key.0 != kind || touched.contains(key));
        for turn in turns {
            if !touched.contains(&turn.key) {
                self.turns.insert(turn.key.clone(), turn);
            }
        }
        self.touched = touched.into_iter().filter(|key| key.0 != kind).collect();
        self.read.insert(kind);
    }

    fn counts(&self) -> BTreeMap<String, u64> {
        let mut last: BTreeMap<&str, &Turn> = BTreeMap::new();
        for turn in self.turns.values().filter(|turn| turn.conversation) {
            last.entry(turn.key.1.as_str())
                .and_modify(|known| {
                    if turn.at_ms > known.at_ms {
                        *known = turn;
                    }
                })
                .or_insert(turn);
        }
        let mut counts = BTreeMap::new();
        for account in last.values().filter_map(|turn| turn.account.as_ref()) {
            *counts.entry(account.clone()).or_insert(0) += 1;
        }
        counts
    }

    fn running_on(&self, account: &str) -> usize {
        self.turns
            .values()
            .filter(|turn| turn.running == Some(true) && turn.account.as_deref() == Some(account))
            .count()
    }

    /// Whether a record that doesn't parse here may be a turn on `account`:
    /// it names that one, or none.
    fn unknown_on(&self, account: &str) -> bool {
        self.turns.values().any(|turn| {
            let named = turn.account.as_deref();
            turn.running.is_none() && named.is_none_or(|named| named == account)
        })
    }
}

/// One book per engine this process is connected to: one, but in tests.
static BOOKS: Mutex<BTreeMap<String, Book>> = Mutex::new(BTreeMap::new());

fn books() -> MutexGuard<'static, BTreeMap<String, Book>> {
    BOOKS.lock().unwrap_or_else(|p| p.into_inner())
}

fn with<R>(engine: &str, act: impl FnOnce(&mut Book) -> R) -> R {
    let mut books = books();
    if !books.contains_key(engine) {
        books.insert(engine.to_string(), Book::default());
    }
    act(books.get_mut(engine).expect("just made"))
}

/// A record was written.
pub(crate) fn note(iii: &IIIClient, turn: impl Into<Turn>) {
    with(iii.address(), |book| book.note(turn.into()));
}

/// A session's record was deleted.
pub(crate) fn forget(iii: &IIIClient, kind: Kind, session_id: &str) {
    with(iii.address(), |book| {
        book.forget(&(kind, session_id.to_string()))
    });
}

/// A write or a deletion failed, and may have landed all the same: the
/// stored records are read again before an account's folder goes.
pub(crate) fn doubt(iii: &IIIClient, kind: Kind, session_id: &str) {
    with(iii.address(), |book| {
        book.doubt(&(kind, session_id.to_string()))
    });
}

/// A read of every record of a kind, from before it is asked for.
pub(crate) struct Reading {
    engine: String,
    doubts: u64,
}

pub(crate) fn reading(iii: &IIIClient) -> Reading {
    Reading {
        engine: iii.address().to_string(),
        doubts: with(iii.address(), |book| book.doubts),
    }
}

impl Reading {
    /// It came back with `turns`: every record, parsed or not.
    pub(crate) fn done(self, kind: Kind, turns: impl Iterator<Item = Turn>) {
        with(&self.engine, |book| book.fill(kind, turns, self.doubts));
    }
}

/// Conversations per account id.
pub(super) fn counts(iii: &IIIClient) -> BTreeMap<String, u64> {
    with(iii.address(), |book| book.counts())
}

/// Why an account's folder can't go now.
#[derive(Debug)]
pub(crate) enum Taken {
    /// So many conversations and sub-agents have a turn on it.
    Running(usize),
    /// The turns could not be read.
    Unread(String),
}

/// An account held for the deletion of its folder, until this is dropped:
/// a turn that starts on it meanwhile sees it ([`being_removed`]).
#[derive(Debug)]
pub(crate) struct Reserved {
    engine: String,
    account: String,
}

impl Reserved {
    /// How long a turn may take from being given its account to asking
    /// whether that one is being removed.
    const GIVEN: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 10_000 });

    /// Hold it until tmux is through with it, and a little longer: a turn
    /// given the account just before finds it gone, not free.
    pub fn outlast(self, through: impl Future<Output = ()> + Send + 'static) {
        tokio::spawn(async move {
            through.await;
            tokio::time::sleep(Self::GIVEN).await;
            drop(self);
        });
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        with(&self.engine, |book| {
            if let Some(count) = book.removing.get_mut(&self.account) {
                *count -= 1;
                if *count == 0 {
                    book.removing.remove(&self.account);
                }
            }
        });
    }
}

/// Hold `account` for the deletion of its folder, unless a turn runs on it.
pub(crate) async fn reserve(deps: &Deps, account: &str) -> Result<Reserved, Taken> {
    read(deps)
        .await
        .map_err(|error| Taken::Unread(error.to_string()))?;
    let engine = deps.iii.address();
    with(engine, |book| {
        if book.read.len() < 2 {
            return Err(Taken::Unread("a turn was being written".into()));
        }
        match book.running_on(account) {
            0 if book.unknown_on(account) => Err(Taken::Unread(
                "another version of the harness wrote the last turn of one".into(),
            )),
            0 => {
                *book.removing.entry(account.to_string()).or_insert(0) += 1;
                Ok(Reserved {
                    engine: engine.to_string(),
                    account: account.to_string(),
                })
            }
            n => Err(Taken::Running(n)),
        }
    })
}

/// Read the stored records of the kinds not known here: the ones from
/// before this process, and those a failed write left in doubt.
async fn read(deps: &Deps) -> Result<(), HarnessError> {
    let missing = |kind| with(deps.iii.address(), |book| !book.read.contains(&kind));
    if missing(Kind::Iii) {
        crate::inflight::read_all_turns(deps).await?;
    }
    if missing(Kind::Foreign) {
        crate::functions::ext_turn::list_records(deps).await?;
    }
    Ok(())
}

/// Whether `account`'s folder is being deleted. Asked once the turn that
/// would run there is written: the removal then saw the turn, or the turn
/// sees the removal.
pub(crate) fn being_removed(iii: &IIIClient, account: &str) -> bool {
    with(iii.address(), |book| book.removing.contains_key(account))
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

    /// A turn of the Claude Code harness.
    fn foreign(session: &str, status: &str, account: Option<&str>, at_ms: i64) -> ExtTurnRecord {
        serde_json::from_value(json!({
            "session_id": session, "turn_id": "t_1", "harness": "claude-code",
            "namespace": "claude-code", "name": "Claude Code", "worker": "provider-claude-code",
            "status": status, "started_at": at_ms,
            "account": account.map(|id| json!({ "id": id, "source": "global" })),
        }))
        .unwrap()
    }

    fn fill(book: &mut Book, records: &[TurnRecord]) {
        let doubts = book.doubts;
        book.fill(Kind::Iii, records.iter().map(Turn::from), doubts);
    }

    fn expected(pairs: &[(&str, u64)]) -> BTreeMap<String, u64> {
        pairs.iter().map(|(id, n)| (id.to_string(), *n)).collect()
    }

    // Prevents: an old record counting over a newer turn, sub-agents counted
    // beside their conversation, or one that left Claude Code still counted.
    #[test]
    fn each_conversation_counts_for_the_account_of_its_last_turn() {
        let mut book = Book::default();
        book.note((&record("s1", 0, Some("studio"))).into());
        fill(
            &mut book,
            &[
                record("s1", 0, Some("personal")),
                record("s2", 0, Some("personal")),
                record("s3", 1, Some("personal")),
                record("s4", 0, None),
            ],
        );
        assert_eq!(book.counts(), expected(&[("personal", 1), ("studio", 1)]));
        book.note((&record("s2", 0, None)).into());
        fill(&mut book, &[record("s2", 0, Some("personal"))]);
        assert_eq!(book.counts(), expected(&[("studio", 1)]));

        // A conversation that went on in the Claude Code harness, and one
        // that left it for a harness with no account.
        book.note((&foreign("s1", "completed", Some("client"), 2)).into());
        book.note((&foreign("s5", "completed", Some("client"), 2)).into());
        assert_eq!(book.counts(), expected(&[("client", 2)]));
        let mut left = record("s5", 0, None);
        left.updated_at = 3;
        book.note((&left).into());
        assert_eq!(book.counts(), expected(&[("client", 1)]));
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
        book.note((&turn("s1", "completed")).into());
        fill(
            &mut book,
            &[turn("s1", "running"), turn("s2", "awaiting_functions")],
        );
        assert_eq!(book.running_on("studio"), 1);
        assert_eq!(book.running_on("personal"), 0);
        book.note((&turn("s1", "running")).into());
        assert_eq!(book.running_on("studio"), 2);
        for ended in ["completed", "cancelled", "failed"] {
            book.note((&turn("s2", ended)).into());
            assert_eq!(book.running_on("studio"), 1, "{ended}");
        }
        // Ended, but its next step is on the way (a queued message).
        let mut goes_on = turn("s2", "completed");
        goes_on.continues = true;
        let mut owes = turn("s3", "cancelled");
        owes.owes_completion = true;
        for turn in [goes_on, owes] {
            book.note((&turn).into());
        }
        assert_eq!(book.running_on("studio"), 3);
        // The Claude Code harness's own.
        book.note((&foreign("s1", "running", Some("studio"), 2)).into());
        assert_eq!(book.running_on("studio"), 4);
        book.note((&foreign("s1", "failed", Some("studio"), 2)).into());
        assert_eq!(book.running_on("studio"), 3);
    }

    // Prevents: a folder deleted under a turn whose record another version
    // of the harness wrote, or kept for good once that record is replaced.
    #[test]
    fn a_record_that_does_not_parse_may_be_a_turn_on_its_account() {
        let mut book = Book::default();
        let unparsed = |session: &str, record: Value| Turn::unparsed(Kind::Iii, session, &record);
        let read = [
            Turn::from(&record("s1", 0, Some("studio"))),
            unparsed("s2", json!({ "account": { "id": "studio" }, "shape": 2 })),
        ];
        book.fill(Kind::Iii, read.into_iter(), 0);
        assert!(book.unknown_on("studio") && !book.unknown_on("personal"));
        assert_eq!(book.running_on("studio"), 0);
        assert_eq!(book.counts(), expected(&[("studio", 1)]));
        // One that names no account may be on any.
        book.note(unparsed("s3", json!({ "shape": 2 })));
        assert!(book.unknown_on("personal"));
        // The next turn there, or the conversation deleted.
        book.note((&record("s2", 0, None)).into());
        book.forget(&(Kind::Iii, "s3".into()));
        assert!(!book.unknown_on("studio") && !book.unknown_on("personal"));
    }

    // Prevents: a read that began before a write or a deletion undoing it.
    #[test]
    fn what_changed_during_a_read_stays_as_written() {
        let mut running = record("s1", 0, Some("studio"));
        running.status = serde_json::from_value(json!("running")).unwrap();
        let mut book = Book::default();
        let asked = book.doubts;
        book.note((&running).into());
        book.forget(&(Kind::Iii, "s1".into()));
        let read = [Turn::from(&running)];
        book.fill(Kind::Iii, read.clone().into_iter(), asked);
        assert_eq!(book.running_on("studio"), 0);
        assert!(book.counts().is_empty());

        // A write that failed may have landed: only a read asked for after
        // it settles that.
        book.doubt(&(Kind::Iii, "s1".into()));
        book.fill(Kind::Iii, read.clone().into_iter(), asked);
        assert!(!book.read.contains(&Kind::Iii));
        book.fill(Kind::Iii, read.into_iter(), book.doubts);
        assert!(book.read.contains(&Kind::Iii));
        assert_eq!(book.running_on("studio"), 1);
    }
}
