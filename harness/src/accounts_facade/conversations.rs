//! Which account each conversation runs on, from the turn records the
//! harness keeps: iii's own ([`TurnRecord`]) and other harnesses'
//! ([`ExtTurnRecord`]).
//!
//! It answers `used_by.conversations`, and keeps an account's folder from
//! being deleted under a turn: [`reserve`] and the turns that start see each
//! other, whichever comes first ([`Given::removal`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use iii_sdk::IIIClient;
use serde_json::Value;

use super::OWNER_MS;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::ExtTurnRecord;
use crate::types::turn::{TurnOptions, TurnRecord};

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
    /// The account it ran on: Claude Code's, or `family`'s.
    account: Option<String>,
    /// The account's family when it isn't Claude Code's (harness-hub W8):
    /// its ids are another family's, and no folder of Claude Code's.
    family: Option<String>,
    /// What it ran on: iii's provider, or the other harness.
    ran_on: Option<String>,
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
    pub(crate) fn session_id(&self) -> &str {
        &self.key.1
    }

    /// The turn of a stored `record` that doesn't parse here.
    pub(crate) fn unparsed(kind: Kind, session_id: &str, record: &Value) -> Self {
        let account = record.pointer("/account/id").and_then(Value::as_str);
        let family = record.pointer("/account/family").and_then(Value::as_str);
        Self {
            key: (kind, session_id.to_string()),
            account: account.map(str::to_string),
            family: family.map(str::to_string),
            ran_on: None,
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
            family: record
                .account
                .as_ref()
                .and_then(|account| account.family.clone()),
            ran_on: provider_of(&record.options).map(str::to_string),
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
            family: record
                .account
                .as_ref()
                .and_then(|account| account.family.clone()),
            ran_on: Some(record.harness.clone()),
            conversation: record.parent_session_id.is_none(),
            running: Some(!record.status.is_terminal()),
            at_ms: last.into_iter().flatten().fold(record.started_at, i64::max),
        }
    }
}

fn provider_of(options: &TurnOptions) -> Option<&str> {
    let named = options.provider.as_deref();
    named.or_else(|| Some(options.model.split_once('/')?.0))
}

/// Conversations by what their last turn ran on.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Counts {
    /// By Claude Code account.
    accounts: BTreeMap<String, u64>,
    /// By another family's account: `(family, account)`.
    families: BTreeMap<(String, String), u64>,
    /// The others, by [`Turn::ran_on`].
    others: BTreeMap<String, u64>,
}

impl Counts {
    /// On a Claude Code account.
    pub fn on(&self, account: &str) -> u64 {
        self.accounts.get(account).copied().unwrap_or(0)
    }

    /// On `family`'s account (another than Claude Code's).
    pub fn of(&self, family: &str, account: &str) -> u64 {
        let key = (family.to_string(), account.to_string());
        self.families.get(&key).copied().unwrap_or(0)
    }

    /// On any of the providers and harnesses `runs` names.
    pub fn by(&self, runs: &[String]) -> u64 {
        let runs: BTreeSet<&String> = runs.iter().collect();
        runs.iter().filter_map(|id| self.others.get(*id)).sum()
    }

    /// The `used_by.conversations` of `family`'s accounts. One account:
    /// every conversation of its harnesses, those whose turns named it too.
    /// Of several, those whose last turn ran on each (harness-hub W8, D478);
    /// a turn that named none (an older harness worker) isn't anybody's.
    pub fn count_into(&self, family: &mut super::wire::Family) {
        if let ([account], false) = (&mut family.accounts[..], family.multi) {
            let named = self.of(&family.id, &account.id);
            account.used_by.conversations = self.by(&family.runs) + named;
        } else if family.multi {
            for account in &mut family.accounts {
                account.used_by.conversations = self.of(&family.id, &account.id);
            }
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
    /// Written or deleted by a call that failed, and may have landed all the
    /// same, since that moment: as known before until the stored record is
    /// read ([`settle`]).
    doubted: BTreeMap<Key, u64>,
    /// The accounts whose folder is being deleted, by how many calls.
    removing: BTreeMap<String, u32>,
    /// The ones among them whose deletion got no answer: they stay held until
    /// one comes ([`Reserved::until`]).
    unanswered: BTreeMap<String, u32>,
    /// When each account's last removal was over, whatever came of it.
    removed: BTreeMap<String, u64>,
    /// The moments of the two above: they only grow.
    moment: u64,
}

impl Book {
    fn note(&mut self, turn: Turn) {
        self.touch(&turn.key);
        self.doubted.remove(&turn.key);
        self.turns.insert(turn.key.clone(), turn);
    }

    fn forget(&mut self, key: &Key) {
        self.touch(key);
        self.doubted.remove(key);
        self.turns.remove(key);
    }

    fn touch(&mut self, key: &Key) {
        if !self.read.contains(&key.0) {
            self.touched.insert(key.clone());
        }
    }

    fn doubt(&mut self, key: &Key) {
        self.touch(key);
        self.moment += 1;
        self.doubted.insert(key.clone(), self.moment);
    }

    /// The stored record of `key`, read since it was `doubted`.
    fn settle(&mut self, key: &Key, doubted: u64, stored: Option<Turn>) {
        // Written since, or in doubt once more.
        if self.doubted.get(key) != Some(&doubted) {
            return;
        }
        match stored {
            Some(turn) => self.note(turn),
            None => self.forget(key),
        }
    }

    /// Every stored record of `kind`.
    fn fill(&mut self, kind: Kind, turns: impl Iterator<Item = Turn>) {
        if self.read.contains(&kind) {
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

    fn counts(&self) -> Counts {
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
        let mut counts = Counts::default();
        for turn in last.values() {
            let (of, by) = match (&turn.account, &turn.family, &turn.ran_on) {
                (Some(account), Some(family), _) => {
                    let key = (family.clone(), account.clone());
                    *counts.families.entry(key).or_insert(0) += 1;
                    continue;
                }
                (Some(account), None, _) => (&mut counts.accounts, account),
                (None, _, Some(ran_on)) => (&mut counts.others, ran_on),
                (None, _, None) => continue,
            };
            *of.entry(by.clone()).or_insert(0) += 1;
        }
        counts
    }

    /// Claude Code's account `account` (the only folders removed here).
    fn claude_code_on(turn: &Turn, account: &str) -> bool {
        turn.family.is_none() && turn.account.as_deref() == Some(account)
    }

    fn running_on(&self, account: &str) -> usize {
        self.turns
            .values()
            .filter(|turn| turn.running == Some(true) && Self::claude_code_on(turn, account))
            .count()
    }

    /// Whether a record that doesn't parse here may be a turn on `account`:
    /// it names that one, or none.
    fn unknown_on(&self, account: &str) -> bool {
        self.turns.values().any(|turn| {
            let named = turn.account.as_deref();
            let theirs = turn.family.is_none() && named.is_none_or(|named| named == account);
            turn.running.is_none() && theirs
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
/// stored record is read before it counts again.
pub(crate) fn doubt(iii: &IIIClient, kind: Kind, session_id: &str) {
    with(iii.address(), |book| {
        book.doubt(&(kind, session_id.to_string()))
    });
}

/// Every stored record of a kind was read: `turns`, parsed or not.
pub(crate) fn all(iii: &IIIClient, kind: Kind, turns: impl Iterator<Item = Turn>) {
    with(iii.address(), |book| book.fill(kind, turns));
}

/// The conversations by account. A record in doubt that can't be read now
/// counts as it was known.
pub(super) async fn counts(deps: &Deps) -> Counts {
    let settled = tokio::time::timeout(Duration::from_millis(OWNER_MS), settle(deps));
    match settled.await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            tracing::debug!(%error, "a turn record in doubt could not be read; counted as known");
        }
        Err(_) => tracing::debug!("the turn records in doubt took too long; counted as known"),
    }
    with(deps.iii.address(), |book| book.counts())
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
/// a turn given it before that, or meanwhile, sees it ([`Given::removal`]).
#[derive(Debug)]
pub(crate) struct Reserved {
    engine: String,
    account: String,
    unanswered: bool,
}

impl Reserved {
    /// Its deletion got no answer: hold it until whoever deletes the folder is
    /// `through`.
    pub fn until(mut self, through: impl Future<Output = ()> + Send + 'static) {
        if !std::mem::replace(&mut self.unanswered, true) {
            with(&self.engine, |book| {
                *book.unanswered.entry(self.account.clone()).or_insert(0) += 1;
            });
        }
        tokio::spawn(async move {
            through.await;
            drop(self);
        });
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        with(&self.engine, |book| {
            one_less(&mut book.removing, &self.account);
            if self.unanswered {
                one_less(&mut book.unanswered, &self.account);
            }
            book.moment += 1;
            book.removed.insert(self.account.clone(), book.moment);
        });
    }
}

fn one_less(counts: &mut BTreeMap<String, u32>, account: &str) {
    if let Some(count) = counts.get_mut(account) {
        *count -= 1;
        if *count == 0 {
            counts.remove(account);
        }
    }
}

/// Hold `account` for the deletion of its folder, unless a turn runs on it.
pub(crate) async fn reserve(deps: &Deps, account: &str) -> Result<Reserved, Taken> {
    read(deps)
        .await
        .map_err(|error| Taken::Unread(error.to_string()))?;
    let engine = deps.iii.address();
    with(engine, |book| {
        if book.read.len() < 2 || !book.doubted.is_empty() {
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
                    unanswered: false,
                })
            }
            n => Err(Taken::Running(n)),
        }
    })
}

/// Read the stored records not known here: the kinds from before this
/// process, and the ones in doubt.
async fn read(deps: &Deps) -> Result<(), HarnessError> {
    let missing = |kind| with(deps.iii.address(), |book| !book.read.contains(&kind));
    if missing(Kind::Iii) {
        crate::inflight::read_all_turns(deps).await?;
    }
    if missing(Kind::Foreign) {
        crate::functions::ext_turn::list_records(deps).await?;
    }
    settle(deps).await
}

/// Read the stored record of every turn in doubt.
async fn settle(deps: &Deps) -> Result<(), HarnessError> {
    let doubted = with(deps.iii.address(), |book| book.doubted.clone());
    let timeout = deps.cfg().await.session_timeout_ms;
    for (key, since) in doubted {
        let (kind, session_id) = &key;
        let stored = match kind {
            Kind::Iii => crate::state::stored_turn(&deps.iii, session_id, timeout).await?,
            Kind::Foreign => crate::functions::ext_turn::stored_turn(deps, session_id).await?,
        };
        with(deps.iii.address(), |book| {
            book.settle(&key, since, stored);
        });
    }
    Ok(())
}

/// The moment a turn begins to be given its account, on an engine.
#[derive(Debug, Clone)]
pub struct Given {
    engine: String,
    at: u64,
}

/// Taken before the accounts are read for a turn.
pub fn giving(iii: &IIIClient) -> Given {
    let engine = iii.address().to_string();
    let at = with(&engine, |book| book.moment);
    Given { engine, at }
}

/// The removal of an account's folder, as a turn that got it sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// Under way, or over since.
    Seen,
    /// tmux was asked for it and hasn't answered: the account is held until
    /// it does.
    Unanswered,
}

impl Given {
    /// Whether `account`'s folder is being deleted, or was since then. Asked
    /// once the turn that would run there is written, however long that took:
    /// the removal then saw the turn, or the turn sees the removal.
    pub fn removal(&self, account: &str) -> Option<Removal> {
        with(&self.engine, |book| {
            let over = book.removed.get(account);
            if book.unanswered.contains_key(account) {
                Some(Removal::Unanswered)
            } else if book.removing.contains_key(account) || over.is_some_and(|o| *o > self.at) {
                Some(Removal::Seen)
            } else {
                None
            }
        })
    }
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
        book.fill(Kind::Iii, records.iter().map(Turn::from));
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
        assert_eq!(
            book.counts().accounts,
            expected(&[("personal", 1), ("studio", 1)])
        );
        book.note((&record("s2", 0, None)).into());
        fill(&mut book, &[record("s2", 0, Some("personal"))]);
        assert_eq!(book.counts().accounts, expected(&[("studio", 1)]));

        // A conversation that went on in the Claude Code harness, and one
        // that left it for a harness with no account.
        book.note((&foreign("s1", "completed", Some("client"), 2)).into());
        book.note((&foreign("s5", "completed", Some("client"), 2)).into());
        assert_eq!(book.counts().accounts, expected(&[("client", 2)]));
        let mut left = record("s5", 0, None);
        left.updated_at = 3;
        book.note((&left).into());
        assert_eq!(book.counts().accounts, expected(&[("client", 1)]));
    }

    // Prevents: the conversations on another family's account counted on a
    // Claude Code one, or not at all.
    #[test]
    fn the_other_families_count_by_what_ran_them() {
        let on = |session: &str, model: &str, provider: Option<&str>| {
            let mut turn = record(session, 0, None);
            turn.options.model = model.into();
            turn.options.provider = provider.map(str::to_string);
            turn
        };
        let mut book = Book::default();
        fill(
            &mut book,
            &[
                on("s1", "antigravity/demo", None),
                on("s2", "demo", Some("antigravity")),
                on("s3", "demo", Some("acme")),
                on("s4", "demo", None),
                record("s5", 0, Some("studio")),
            ],
        );
        let mut foreign = foreign("s6", "completed", None, 2);
        foreign.harness = "acp-antigravity".into();
        book.note((&foreign).into());
        let counts = book.counts();
        let runs = ["antigravity", "acp-antigravity", "antigravity"].map(str::to_string);
        assert_eq!(counts.by(&runs), 3);
        assert_eq!(counts.by(&["claude-code".into()]), 0);
        assert_eq!(counts.on("studio"), 1);
    }

    // Prevents: a Codex conversation counted on (or holding the folder of)
    // the Claude Code account of the same id, or on no Codex account
    // (harness-hub W8).
    #[test]
    fn another_family_s_account_counts_as_its_own() {
        let codex = |session: &str, status: &str, account: &str| {
            let mut turn = foreign(session, status, None, 2);
            turn.harness = "acp-codex".into();
            turn.account = serde_json::from_value(
                json!({ "id": account, "source": "project", "family": "codex" }),
            )
            .unwrap();
            turn
        };
        let mut book = Book::default();
        fill(&mut book, &[record("s1", 0, Some("studio"))]);
        for turn in [
            codex("s2", "running", "studio"),
            codex("s3", "completed", "studio"),
            codex("s4", "completed", "default"),
        ] {
            book.note((&turn).into());
        }
        let counts = book.counts();
        assert_eq!(counts.accounts, expected(&[("studio", 1)]));
        assert_eq!(
            (counts.of("codex", "studio"), counts.of("codex", "default")),
            (2, 1)
        );
        assert_eq!(counts.of("antigravity", "studio"), 0);
        assert_eq!(counts.by(&["acp-codex".into()]), 0);
        assert_eq!(book.running_on("studio"), 0);
        let unparsed = json!({ "account": { "id": "studio", "family": "codex" }, "shape": 2 });
        book.note(Turn::unparsed(Kind::Foreign, "s5", &unparsed));
        assert!(!book.unknown_on("studio"));
    }

    // Prevents: a single-account family's conversations whose turns named
    // its account left out of its count (CodeRabbit on #2495): its owner
    // lists a default, so the harness tags them with the family.
    #[test]
    fn a_single_account_family_counts_its_named_conversations_too() {
        let fixture =
            include_str!("../../../crates/harness-accounts/fixtures/list_antigravity.json");
        let list: Value = serde_json::from_str(fixture).unwrap();
        let mut family: super::super::wire::Family =
            serde_json::from_value(list["harnesses"][0].clone()).unwrap();
        assert!(!family.multi);
        let turn = |session: &str, account: Option<&str>| {
            let mut turn = foreign(session, "completed", None, 2);
            turn.harness = "antigravity".into();
            if let Some(account) = account {
                turn.account = serde_json::from_value(
                    json!({ "id": account, "source": "global", "family": "antigravity" }),
                )
                .unwrap();
            }
            turn
        };
        let mut book = Book::default();
        for turn in [turn("s1", Some("default")), turn("s2", None)] {
            book.note((&turn).into());
        }
        book.counts().count_into(&mut family);
        assert_eq!(family.accounts[0].used_by.conversations, 2);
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
        book.fill(Kind::Iii, read.into_iter());
        assert!(book.unknown_on("studio") && !book.unknown_on("personal"));
        assert_eq!(book.running_on("studio"), 0);
        assert_eq!(book.counts().accounts, expected(&[("studio", 1)]));
        // One that names no account may be on any.
        book.note(unparsed("s3", json!({ "shape": 2 })));
        assert!(book.unknown_on("personal"));
        // The next turn there, or the conversation deleted.
        book.note((&record("s2", 0, None)).into());
        book.forget(&(Kind::Iii, "s3".into()));
        assert!(!book.unknown_on("studio") && !book.unknown_on("personal"));
    }

    // Prevents: a read that began before a write or a deletion undoing it, or
    // a turn lost from the counts by a deletion the state worker refused.
    #[test]
    fn what_changed_during_a_read_stays_as_written() {
        let mut running = record("s1", 0, Some("studio"));
        running.status = serde_json::from_value(json!("running")).unwrap();
        let key = (Kind::Iii, "s1".to_string());
        let turn = || Turn::from(&running);
        let mut book = Book::default();
        book.note(turn());
        book.forget(&key);
        book.fill(Kind::Iii, [turn()].into_iter());
        assert_eq!(book.running_on("studio"), 0);
        assert!(book.counts().accounts.is_empty());

        // As known, until the stored record says.
        book.note(turn());
        book.doubt(&key);
        let first = book.doubted[&key];
        assert_eq!(book.running_on("studio"), 1);
        book.doubt(&key);
        // Read before the second one.
        book.settle(&key, first, None);
        assert_eq!(book.running_on("studio"), 1);
        book.settle(&key, book.doubted[&key], None);
        assert!(book.doubted.is_empty() && book.counts().accounts.is_empty());

        // Written since the read was asked for.
        book.doubt(&key);
        let asked = book.doubted[&key];
        book.note(turn());
        book.settle(&key, asked, None);
        assert_eq!(book.running_on("studio"), 1);
    }

    // Prevents: a read of all the records settling one in doubt with what
    // was there before the write that failed.
    #[test]
    fn a_read_under_way_settles_no_doubt() {
        let key = (Kind::Iii, "s1".to_string());
        let mut book = Book::default();
        book.doubt(&key);
        fill(&mut book, &[record("s1", 0, Some("studio"))]);
        assert!(book.counts().accounts.is_empty() && book.doubted.contains_key(&key));
    }
}
