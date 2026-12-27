//! One family's accounts, for its owner and its functions: who they are,
//! whether they are signed in, how much of their usage is used, which one is
//! the default. The default is a pointer (D125): it says where new runs go,
//! and moves no file.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::{
    OwnedMutexGuard, OwnedSemaphorePermit, RwLock, Semaphore, broadcast, oneshot, watch,
};
use tokio::task::JoinHandle;
use tokio::time::{timeout, timeout_at};

use crate::harness::{Harness, Held, Identity, Place, Spec};
use crate::registry::{
    Book, DEFAULT, Delete, Entry, GLOBAL, Hold, Registry, Went, unknown_account,
};
use crate::sign_in::{Live, who};
use crate::terminal::SUPPORTED;
use crate::wire::{
    Account, AccountState, AccountUsage, AccountUsageRow, AddRequest, CONTRACT, Can, ChangeKind,
    CredentialRequest, CredentialResponse, DescribeResponse, Family, FamilyError, FamilyInfo,
    FamilyState, FamilyUsage, ListRequest, ListResponse, OwnerEvent, Refusal, RemoveRequest,
    RemoveResponse, SetDefaultRequest, SetDefaultResponse, Shape, SignInState, SwitchState,
    UpdateRequest, UsageReadRequest, UsageReadResponse, UsedBy,
};
use crate::{not_supported, now_ms};

/// How long after someone read the accounts their usage goes on being read
/// (contract §1.5).
const WATCHED_FOR: Duration = Duration::from_secs(10 * 60);
/// How often a watched family is looked at.
const LOOK_EVERY: Duration = Duration::from_secs(30);
/// How often a person may have an account's usage read (contract §2.2), where
/// it isn't read more often anyway.
const REFRESH_EVERY: Duration = Duration::from_secs(60);
/// The longest one reading may take (contract §1.3: 25 s for a `refresh`).
const READING: Duration = Duration::from_secs(20);
/// The longest `usage::read` waits for all of them without a `refresh`, which
/// waits as long as an act (contract §1.3).
const READ_WAIT: Duration = Duration::from_secs(10);
/// How many accounts it reads at once: each may start a CLI.
const READ_AT_ONCE: usize = 4;
/// How long `list` waits for it before it answers the one before.
const LIST_WAIT: Duration = Duration::from_secs(3);

/// How long a sign-in's steps may take. Tests shorten them.
#[derive(Debug, Clone, Copy)]
pub struct Clocks {
    /// The CLI's, to show its page.
    pub page: Duration,
    /// The CLI's, to check what the person sent.
    pub check: Duration,
    /// How long a sign-in that ended is still told, and an account made for
    /// one that failed is kept for another try.
    pub linger: Duration,
    /// The CLI's, to go on SIGTERM.
    pub stop: Duration,
    /// The adapter's, to say something about an account.
    pub answer: Duration,
    /// How long a request waits for what else goes on with its account.
    pub alone: Duration,
    /// How long a caller waits for the adapter to sign one out, to fetch its
    /// token or to read their usage, which goes on after that.
    pub act: Duration,
    /// How long that may go on at all: then it is dropped where it is, and
    /// the account let go. What is done with [`Accounts::with_account`] says
    /// so itself.
    pub give_up: Duration,
}

impl Default for Clocks {
    fn default() -> Self {
        Self {
            page: Duration::from_secs(45),
            check: Duration::from_secs(60),
            linger: Duration::from_secs(60),
            stop: Duration::from_secs(3),
            answer: Duration::from_secs(5),
            alone: Duration::from_secs(20),
            act: Duration::from_secs(20),
            give_up: Duration::from_secs(2 * 60),
        }
    }
}

/// The accounts of one [`Harness`]. Clones are the same accounts.
pub struct Accounts<H>(pub(crate) Arc<Inner<H>>);

impl<H> Clone for Accounts<H> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

pub(crate) struct Inner<H> {
    pub harness: H,
    pub spec: Spec,
    pub registry: Registry,
    pub clocks: Clocks,
    /// The sign-ins under way and those that ended a moment ago, in order.
    pub sign_ins: Mutex<Vec<Arc<Live>>>,
    /// Read by each start while it goes on, and to begin an act; the shutdown
    /// waits for them.
    pub starts: RwLock<()>,
    pub closing: watch::Sender<bool>,
    pub tasks: Mutex<Vec<JoinHandle<()>>>,
    /// What the adapter does to accounts now ([`Self::act`]).
    pub acts: Mutex<Vec<JoinHandle<()>>>,
    /// Which account that is, and what it does, for who waits for it.
    doing: Arc<Mutex<HashMap<String, String>>>,
    gates: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
    swept: Mutex<Option<Instant>>,
    /// The default account as the list named it last.
    last_default: Mutex<LastDefault>,
    /// Held while another is made that, until it is told here too: of two at
    /// once the later in the list is the later here.
    making_default: tokio::sync::Mutex<()>,
    /// Who each account was when that could be told last.
    known: Mutex<HashMap<String, Identity>>,
    readings: Mutex<HashMap<String, Arc<Reading>>>,
    changes: broadcast::Sender<OwnerEvent>,
    revision: AtomicU64,
    /// The accounts as somebody saw them last, while they are watched.
    seen: Mutex<Option<Seen>>,
    /// The accounts a sign-in is done on that couldn't be written down as
    /// such, and what tells each from another with its id: they stay.
    pub keeps: Mutex<HashMap<String, String>>,
    watched: Mutex<Option<Instant>>,
}

#[derive(Default)]
struct LastDefault {
    id: Option<String>,
    /// How often this process made one the default.
    made: u64,
}

/// An account's latest usage. One reading at a time.
#[derive(Default)]
struct Reading {
    at: tokio::sync::Mutex<Option<Instant>>,
    usage: Mutex<Option<AccountUsage>>,
}

pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl<H: Harness> Accounts<H> {
    pub fn new(harness: H) -> Self {
        Self::with_clocks(harness, Clocks::default())
    }

    pub fn with_clocks(harness: H, clocks: Clocks) -> Self {
        let spec = harness.spec();
        let root = harness.root().filter(|_| !spec.one_store);
        let registry = Registry::new(root, spec.name, harness.builtin_folder(), spec.expires);
        if let Err(refusal) = registry.apart() {
            tracing::error!(family = spec.id, error = refusal.message, "no accounts");
        }
        Self(Arc::new(Inner {
            registry,
            harness,
            spec,
            clocks,
            sign_ins: Mutex::default(),
            starts: RwLock::default(),
            closing: watch::Sender::new(false),
            tasks: Mutex::default(),
            acts: Mutex::default(),
            doing: Arc::default(),
            gates: Mutex::default(),
            swept: Mutex::default(),
            last_default: Mutex::default(),
            making_default: Default::default(),
            known: Mutex::default(),
            readings: Mutex::default(),
            changes: broadcast::Sender::new(64),
            // From the clock, so a restarted owner never answers an old one.
            revision: AtomicU64::new(now_ms()),
            seen: Mutex::default(),
            keeps: Mutex::default(),
            watched: Mutex::default(),
        }))
    }

    pub fn harness(&self) -> &H {
        &self.0.harness
    }

    /// What changes from now on, for the owner itself (the models an account
    /// has, a token it keeps). While the accounts are watched, one of this
    /// process may be told twice.
    pub fn changes(&self) -> broadcast::Receiver<OwnerEvent> {
        self.0.changes.subscribe()
    }

    /// Where the CLI keeps `account`; the default one for `None` and `global`:
    /// what a run that names none asks. While the list can't be read that is
    /// the one it named last, and nobody's when this process never read it:
    /// the built-in account may be another person.
    pub async fn place(&self, account: Option<&str>) -> Result<Place, Refusal> {
        let inner = &self.0;
        let refusal = match inner.place(account).await {
            Err(refusal) if refusal.code != "unknown_account" => refusal,
            told => return told,
        };
        tracing::warn!(
            family = inner.spec.id,
            error = refusal.message,
            "the accounts can't be read"
        );
        let last = || locked(&inner.last_default).id.clone();
        let id = match account.map(str::trim) {
            None | Some("" | GLOBAL) => match last() {
                Some(id) => id,
                // There can be no other one, whatever the list says.
                None if inner.has_no_others().await => DEFAULT.into(),
                None => return Err(refusal),
            },
            // It is there without a list.
            Some(DEFAULT) => DEFAULT.into(),
            Some(_) => return Err(refusal),
        };
        Ok(inner.place_of(&id))
    }

    /// Once the worker stops ([`Self::shutdown`]): for what an adapter does
    /// that must not be cut short, and can be told to end.
    pub async fn closed(&self) {
        self.0.closed().await;
    }

    pub fn describe(&self) -> DescribeResponse {
        let spec = &self.0.spec;
        DescribeResponse {
            contract: CONTRACT,
            families: vec![FamilyInfo {
                id: spec.id.into(),
                name: spec.name.into(),
                multi: self.0.multi(),
                sign_in: self.0.shapes().to_vec(),
                can: self.0.can(),
                runs: self.0.runs(),
            }],
            owner: true,
            can_own: true,
            via: None,
        }
    }

    pub async fn list(&self, request: ListRequest) -> Result<ListResponse, Refusal> {
        self.0.check(request.harness.as_deref())?;
        self.0.watch();
        let family = self.0.family().await;
        // What changes from here on is told ([`Self::follow`]).
        if family.state != FamilyState::Unavailable {
            locked(&self.0.seen).get_or_insert_with(|| Seen::of(&family));
        }
        Ok(ListResponse {
            contract: CONTRACT,
            harnesses: vec![family],
        })
    }

    pub async fn usage_read(
        &self,
        request: UsageReadRequest,
    ) -> Result<UsageReadResponse, Refusal> {
        let inner = &self.0;
        inner.check(request.harness.as_deref())?;
        let refresh = request.refresh.unwrap_or(false);
        let wait = match refresh {
            true => inner.clocks.act,
            false => inner.clocks.act.min(READ_WAIT),
        };
        let until = tokio::time::Instant::now() + wait;
        inner.watch();
        let book = timeout_at(until, async {
            inner.sweep().await;
            inner.read_book().await
        });
        let book = book.await.unwrap_or_else(|_| {
            Err(Refusal::busy(
                "The accounts could not be read in time: try again.",
            ))
        })?;
        let mut accounts: Vec<Entry> = book.accounts().cloned().collect();
        if let Some(wanted) = given(&request.account) {
            accounts.retain(|entry| entry.id == wanted);
            if accounts.is_empty() {
                return Err(unknown_account(wanted));
            }
        }
        let turns = Arc::new(Semaphore::new(READ_AT_ONCE));
        let read = |entry: Entry| {
            let (inner, turns, id) = (inner.clone(), turns.clone(), entry.id.clone());
            let reading = tokio::spawn(async move {
                let turn = turns.acquire_owned().await.ok();
                let place = inner.place_of(&id);
                match inner.identity(&place).await.held {
                    Held::Nothing => None,
                    _ => inner.usage(&place, refresh, turn).await,
                }
            });
            (entry.id, reading)
        };
        let reading: Vec<_> = accounts.into_iter().map(read).collect();
        let mut rows = Vec::with_capacity(reading.len());
        for (id, mut reading) in reading {
            let usage = match timeout_at(until, &mut reading).await {
                Ok(usage) => usage.unwrap_or_default(),
                // What it asked the adapter goes on; one whose turn hasn't
                // come asks nothing.
                Err(_) => {
                    reading.abort();
                    inner.last_usage(&id)
                }
            };
            rows.push(AccountUsageRow { id, usage });
        }
        Ok(UsageReadResponse {
            harnesses: vec![FamilyUsage {
                id: inner.spec.id.into(),
                accounts: rows,
            }],
        })
    }

    pub async fn set_default(
        &self,
        request: SetDefaultRequest,
    ) -> Result<SetDefaultResponse, Refusal> {
        let inner = &self.0;
        inner.check(Some(&request.harness))?;
        inner.for_many("change its default account")?;
        let (place, since) = inner.named(Some(&request.account)).await?;
        let _one = inner.alone(&place.account).await?;
        // Its sign-in may still end without one, and take the account away.
        let hold = match inner.live_on(&place.account) {
            Some(_) => return Err(signing_in()),
            None => inner.hold(&place.account).await?,
        };
        inner.still(&place.account, since).await?;
        // The built-in one always can: it is how things were with no accounts,
        // and the way to remove the only other one.
        if !place.builtin {
            if hold.may_run() {
                return Err(still_running());
            }
            if inner.identity(&place).await.held == Held::Nothing {
                return Err(Refusal::new(
                    "not_signed_in",
                    "This account isn't signed in: sign it in first.",
                ));
            }
        }
        let state = if inner.make_default(&place.account).await? {
            SwitchState::Switched
        } else {
            SwitchState::Unchanged
        };
        Ok(SetDefaultResponse {
            state,
            default: place.account,
            following: 0,
            restarted: Vec::new(),
            after_turn: Vec::new(),
            waiting_for: Vec::new(),
            waiting_for_sessions: Vec::new(),
            sessions_error: None,
        })
    }

    /// An account without signing it in.
    pub async fn add(&self, request: AddRequest) -> Result<Account, Refusal> {
        let inner = &self.0;
        inner.check(Some(&request.harness))?;
        inner.for_many("have another account")?;
        let entry = inner
            .registry(move |registry| {
                registry.add(request.name.as_deref(), request.color.as_deref())
            })
            .await?;
        inner.tell(ChangeKind::Accounts, Some(&entry.id));
        Ok(inner.account(entry).await)
    }

    pub async fn update(&self, request: UpdateRequest) -> Result<Account, Refusal> {
        let inner = &self.0;
        inner.check(Some(&request.harness))?;
        inner.for_many("be changed")?;
        if request.shared.is_some() {
            return Err(not_supported("These accounts share nothing."));
        }
        let id = request.account.trim().to_string();
        let changed = {
            let id = id.clone();
            inner
                .registry(move |registry| {
                    registry.update(&id, request.name.as_deref(), request.color.as_deref())
                })
                .await?
        };
        if changed {
            inner.tell(ChangeKind::Accounts, Some(&id));
        }
        let book = inner.read_book().await?;
        let entry = book.get(&id).ok_or_else(|| unknown_account(&id))?;
        Ok(inner.account(entry.clone()).await)
    }

    /// Refused while it is signing in, and with `delete_files` while the
    /// adapter says that something runs on its folder. What an earlier sign-in
    /// left running, which nobody here can end, holds back the folder alone.
    /// Where there is only one account it is signed out.
    pub async fn remove(&self, request: RemoveRequest) -> Result<RemoveResponse, Refusal> {
        let inner = &self.0;
        inner.check(Some(&request.harness))?;
        let id = request.account.trim().to_string();
        let since = |book: &Book| book.get(&id).map(|entry| entry.created_at_ms);
        let asked = since(&inner.read_book().await?);
        // No sign-in of it starts meanwhile.
        let one = inner.alone(&id).await?;
        if asked.is_none() {
            return Ok(RemoveResponse { removed: false });
        }
        if inner.live_on(&id).is_some() {
            return Err(signing_in());
        }
        let place = inner.place_of(&id);
        if !inner.multi() && inner.spec.sign_out {
            let signed_in = inner.identity(&place).await.held != Held::Nothing;
            if signed_in {
                let acting = inner.clone();
                let sign_out = async move {
                    let signed_out = acting.harness.sign_out(&place).await;
                    // Also when nobody waits for it any more.
                    acting.forget(&place.account);
                    acting.tell(ChangeKind::Accounts, Some(&place.account));
                    signed_out
                };
                let limit = inner.clocks.give_up;
                inner.act(one, &id, "signing out", limit, sign_out).await?;
            }
            return Ok(RemoveResponse { removed: signed_in });
        }
        inner.for_many("be removed")?;
        let hold = inner.hold(&id).await?;
        // Under the hold: another process may have changed the default, or
        // removed it and given its id to another.
        let book = inner.read_book().await?;
        if since(&book) != asked {
            return Ok(RemoveResponse { removed: false });
        }
        let default = book.default() == id;
        let delete = request.delete_files.unwrap_or(false);
        if delete
            && !place.builtin
            && !default
            && let Some(why) = inner.in_use(place).await
        {
            return Err(Refusal {
                code: "in_use".into(),
                ..Refusal::busy(why)
            });
        }
        let went = {
            let id = id.clone();
            inner
                .registry(move |registry| {
                    let went = registry.remove(&id, delete, &hold);
                    drop(hold);
                    went
                })
                .await?
        };
        if went != Went::Not {
            inner.forget(&id);
            inner.tell(ChangeKind::Accounts, Some(&id));
        }
        match went {
            Went::Not => Ok(RemoveResponse { removed: false }),
            Went::Whole => Ok(RemoveResponse { removed: true }),
            Went::FolderStays(why) => Err(Refusal::new(
                "failed",
                format!(
                    "The account is off the list, but its folder could not be deleted yet \
                     ({why}): iii will try again."
                ),
            )),
        }
    }

    /// Renewed by one at a time, and not while a sign-in's CLI may write the
    /// same files, here or on another engine (which nobody knows of where there
    /// is only one account). That one may be open for minutes: a token that
    /// still works is answered all the same.
    pub async fn credential(
        &self,
        request: CredentialRequest,
    ) -> Result<CredentialResponse, Refusal> {
        let inner = &self.0;
        let (place, since) = inner.named(Some(&request.account)).await?;
        let one = inner.alone(&place.account).await?;
        let hold = match inner.live_on(&place.account) {
            Some(_) => None,
            None => inner.hold(&place.account).await.ok(),
        };
        let hold = hold.filter(|hold| !hold.may_run());
        inner.still(&place.account, since).await?;
        let (acting, id) = (inner.clone(), place.account.clone());
        let credential = async move {
            let credential = acting.harness.credential(&place, hold.is_some()).await?;
            if hold.is_none() {
                // Nothing kept it that one's.
                acting.still(&place.account, since).await?;
            }
            Ok(credential)
        };
        let limit = inner.clocks.give_up;
        inner
            .act(one, &id, "fetching its token", limit, credential)
            .await
    }

    /// Do something to what the CLI keeps of `account` while nothing else
    /// can: no sign-in, no removal, on any engine of this computer; on this
    /// one alone for a family of one account, which has nothing to hold over
    /// several. `doing` names it for a person ("renewing its sign-in"): who
    /// wants the account meanwhile is told. Like a sign-out it goes on when
    /// nobody waits any more; it is dropped where it is after `limit`.
    pub async fn with_account<T: Send + 'static>(
        &self,
        account: &str,
        doing: &str,
        limit: Duration,
        act: impl Future<Output = Result<T, Refusal>> + Send + 'static,
    ) -> Result<T, Refusal> {
        let inner = &self.0;
        let (Place { account: id, .. }, since) = inner.named(Some(account)).await?;
        let one = inner.alone(&id).await?;
        if inner.live_on(&id).is_some() {
            return Err(signing_in());
        }
        let hold = inner.hold(&id).await?;
        if hold.may_run() {
            return Err(still_running());
        }
        inner.still(&id, since).await?;
        let act = async move {
            let _hold = hold;
            act.await
        };
        inner.act(one, &id, doing, limit, act).await
    }

    /// Look at the accounts while someone watches them (they read them less
    /// than ten minutes ago, or `observed` says so) and tell what changed
    /// outside this process: a sign-in in a terminal, a usage reading.
    pub(crate) async fn follow(self, observed: impl Fn() -> bool) {
        let every = self
            .0
            .spec
            .usage_every
            .unwrap_or(LOOK_EVERY)
            .min(LOOK_EVERY);
        loop {
            if timeout(every, self.0.closed()).await.is_ok() {
                return;
            }
            let watched = locked(&self.0.watched).is_some_and(|at| at.elapsed() < WATCHED_FOR);
            if !watched && !observed() {
                *locked(&self.0.seen) = None;
                continue;
            }
            let family = self.0.family().await;
            if family.state == FamilyState::Unavailable {
                continue;
            }
            let now = Seen::of(&family);
            // What this process changed and told is told again: nobody can say
            // that somebody else changed nothing in the same moment.
            let before = locked(&self.0.seen).replace(now.clone());
            let changes = before.map(|before| before.changes(&now));
            for (kind, account) in changes.unwrap_or_default() {
                self.0.tell(kind, account.as_deref());
            }
        }
    }
}

/// The accounts as last looked at, without what a clock changes.
#[derive(Clone, PartialEq)]
struct Seen {
    default: Option<String>,
    accounts: BTreeMap<String, Value>,
    usage: BTreeMap<String, Value>,
}

impl Seen {
    fn of(family: &Family) -> Self {
        let mut accounts = BTreeMap::new();
        let mut usage = BTreeMap::new();
        for account in &family.accounts {
            let mut told = serde_json::to_value(account).unwrap_or_default();
            let mut read = told["usage"].take();
            if let Some(read) = read.as_object_mut() {
                read.remove("as_of_ms");
            }
            accounts.insert(account.id.clone(), told);
            usage.insert(account.id.clone(), read);
        }
        Self {
            default: family.default.clone(),
            accounts,
            usage,
        }
    }

    /// What `now` has that this has not.
    fn changes(&self, now: &Self) -> Vec<(ChangeKind, Option<String>)> {
        let mut changes = Vec::new();
        if let Some(account) = differing(&self.accounts, &now.accounts) {
            changes.push((ChangeKind::Accounts, account));
        }
        if self.default != now.default {
            changes.push((ChangeKind::Default, now.default.clone()));
        }
        if let Some(account) = differing(&self.usage, &now.usage) {
            changes.push((ChangeKind::Usage, account));
        }
        changes
    }
}

/// The account that differs, `Some(None)` when several do.
fn differing(
    before: &BTreeMap<String, Value>,
    now: &BTreeMap<String, Value>,
) -> Option<Option<String>> {
    let ids: std::collections::BTreeSet<&String> = before.keys().chain(now.keys()).collect();
    let mut differ = ids.into_iter().filter(|id| before.get(*id) != now.get(*id));
    let first = differ.next()?;
    Some(differ.next().is_none().then(|| first.clone()))
}

pub(crate) fn given(field: &Option<String>) -> Option<&str> {
    field
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// Another CLI in the folder would write over what that one still may.
pub(crate) fn still_running() -> Refusal {
    Refusal::busy(
        "Something of an earlier sign-in may still run on this account: try again in a moment. If \
         it stays so, restart this computer.",
    )
}

fn signing_in() -> Refusal {
    Refusal::new(
        "signing_in",
        "This account is signing in: cancel that first.",
    )
}

/// What is done to an account, told until this is dropped.
struct Doing {
    all: Arc<Mutex<HashMap<String, String>>>,
    account: String,
}

impl Drop for Doing {
    fn drop(&mut self) {
        locked(&self.all).remove(&self.account);
    }
}

/// A question nobody waits for any more is not asked on.
struct Asked<T>(JoinHandle<T>);

impl<T> Drop for Asked<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl<H: Harness> Inner<H> {
    // ── asking the adapter ──

    /// What the adapter answers to a question, on a task of its own: one that
    /// hangs or panics is `None` after `limit`, and holds up nobody else. It
    /// ends with whoever asks.
    pub async fn ask<T, F>(
        self: &Arc<Self>,
        limit: Duration,
        ask: impl FnOnce(Arc<Self>) -> F,
    ) -> Option<T>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let mut asked = Asked(tokio::spawn(ask(self.clone())));
        if let Ok(answer) = timeout(limit, &mut asked.0).await {
            return answer.ok();
        }
        tracing::warn!(family = self.spec.id, "the adapter did not answer in time");
        None
    }

    /// What the adapter does to an account, `alone` with it to its end: half a
    /// sign-out, or a token renewed and lost, is worse than a late one.
    /// Whoever asked is told `busy` meanwhile. One that hangs is dropped in
    /// the end, after `limit`, or the account would never be let go.
    pub async fn act<T: Send + 'static>(
        &self,
        alone: OwnedMutexGuard<()>,
        account: &str,
        what: &str,
        limit: Duration,
        act: impl Future<Output = Result<T, Refusal>> + Send + 'static,
    ) -> Result<T, Refusal> {
        let (done, answer) = oneshot::channel();
        let name = self.spec.name;
        {
            let _start = self.starts.read().await;
            self.going()?;
            let what = what.to_string();
            locked(&self.doing).insert(account.into(), what.clone());
            let doing = Doing {
                all: self.doing.clone(),
                account: account.into(),
            };
            let task = tokio::spawn(async move {
                let _alone = alone;
                let _doing = doing;
                match timeout(limit, act).await {
                    Ok(acted) => drop(done.send(acted)),
                    Err(_) => tracing::warn!(harness = name, "gave up {what}: it hangs"),
                }
            });
            let mut acts = locked(&self.acts);
            acts.retain(|act| !act.is_finished());
            acts.push(task);
        }
        match timeout(self.clocks.act, answer).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err(Refusal::new("failed", format!("{name} failed {what}."))),
            Err(_) => Err(self.still_doing(what)),
        }
    }

    fn still_doing(&self, what: &str) -> Refusal {
        let name = self.spec.name;
        Refusal::busy(format!("{name} is still {what}: try again in a moment."))
    }

    /// Who the account is signed in as; unknown when nobody could tell in
    /// time.
    pub async fn identity(self: &Arc<Self>, place: &Place) -> Identity {
        let asked = place.clone();
        let identity = self
            .ask(self.clocks.answer, |inner| async move {
                inner.harness.identity(&asked).await
            })
            .await
            .unwrap_or_default();
        if identity.held != Held::Unknown {
            let known = locked(&self.known).insert(place.account.clone(), identity.clone());
            // Somebody else signed in outside this process: the usage read
            // before is not theirs. A refused sign-in that names nobody is still
            // the same one's.
            let nobody = identity.held == Held::Refused && who(&identity) == [None; 3];
            if !nobody && known.is_some_and(|known| who(&known) != who(&identity)) {
                locked(&self.readings).remove(&place.account);
            }
        }
        identity
    }

    /// What the CLI itself keeps there; unknown when nobody could tell in time.
    pub async fn cli_identity(self: &Arc<Self>, place: &Place) -> Identity {
        let place = place.clone();
        self.ask(self.clocks.answer, |inner| async move {
            inner.harness.cli_identity(&place).await
        })
        .await
        .unwrap_or_default()
    }

    /// Whether the CLI is here. One nobody could look for in time counts as
    /// there: starting it says more.
    pub async fn installed(self: &Arc<Self>) -> Result<(), String> {
        self.ask(self.clocks.answer, |inner| async move {
            tokio::task::spawn_blocking(move || inner.harness.installed()).await
        })
        .await
        .and_then(Result::ok)
        .unwrap_or(Ok(()))
    }

    /// Alone with `what` (an account's id, a `client_ref`) in this process.
    pub async fn alone(&self, what: &str) -> Result<OwnedMutexGuard<()>, Refusal> {
        let gate = {
            let mut gates = locked(&self.gates);
            gates.retain(|_, gate| gate.strong_count() > 0);
            let there = gates.get(what).and_then(Weak::upgrade);
            there.unwrap_or_else(|| {
                let gate = Arc::default();
                gates.insert(what.into(), Arc::downgrade(&gate));
                gate
            })
        };
        let alone = timeout(self.clocks.alone, gate.lock_owned()).await;
        alone.map_err(|_| match locked(&self.doing).get(what) {
            Some(doing) => self.still_doing(doing),
            None => Refusal::busy("Something else is still being done to this account: try again."),
        })
    }

    /// Once the worker stops.
    pub async fn closed(&self) {
        let mut closing = self.closing.subscribe();
        let _ = closing.wait_for(|closing| *closing).await;
    }

    pub fn multi(&self) -> bool {
        self.registry.folder(DEFAULT).is_some()
    }

    /// How to sign in here.
    pub fn shapes(&self) -> &'static [Shape] {
        if SUPPORTED { self.spec.shapes } else { &[] }
    }

    fn can(&self) -> Can {
        let multi = self.multi();
        Can {
            add: multi && !self.shapes().is_empty(),
            set_default: multi,
            update: multi,
            remove: multi,
            sign_out: !multi && self.spec.sign_out,
            rules: false,
            usage: self.spec.usage_every.is_some(),
            pin: self.spec.pin.to_vec(),
        }
    }

    fn runs(&self) -> Vec<String> {
        self.spec.runs.iter().map(|id| id.to_string()).collect()
    }

    /// The family a request names is this one.
    pub fn check(&self, harness: Option<&str>) -> Result<(), Refusal> {
        match harness.map(str::trim) {
            None => Ok(()),
            Some(id) if id == self.spec.id => Ok(()),
            Some(id) => Err(Refusal::new(
                "unknown_harness",
                format!("{} holds no {id:?} accounts.", self.spec.worker),
            )),
        }
    }

    fn for_many(&self, what: &str) -> Result<(), Refusal> {
        if self.multi() {
            return Ok(());
        }
        Err(not_supported(&format!(
            "{} has one account on this computer: it can't {what}.",
            self.spec.name
        )))
    }

    /// The registry's functions block: on a thread of their own.
    pub async fn registry<T: Send + 'static>(
        &self,
        run: impl FnOnce(&Registry) -> Result<T, Refusal> + Send + 'static,
    ) -> Result<T, Refusal> {
        let registry = self.registry.clone();
        let run = move || registry.apart().and_then(|()| run(&registry));
        tokio::task::spawn_blocking(run)
            .await
            .unwrap_or_else(|_| Err(Refusal::new("failed", "The accounts could not be read.")))
    }

    async fn read_book(&self) -> Result<Book, Refusal> {
        let made = locked(&self.last_default).made;
        let book = self.registry(Registry::read).await?;
        let mut last = locked(&self.last_default);
        // One read before another was made the default says what no longer is.
        if last.made == made {
            last.id = Some(book.default().into());
        }
        Ok(book)
    }

    /// Whether there can be no account but the built-in one.
    async fn has_no_others(&self) -> bool {
        let registry = self.registry.clone();
        let apart = tokio::task::spawn_blocking(move || registry.apart()).await;
        matches!(apart, Ok(Err(_)))
    }

    pub fn place_of(&self, id: &str) -> Place {
        let builtin = id == DEFAULT;
        Place {
            account: id.into(),
            folder: if builtin {
                self.harness.builtin_folder()
            } else {
                self.registry.folder(id)
            },
            builtin,
        }
    }

    pub async fn place(&self, account: Option<&str>) -> Result<Place, Refusal> {
        Ok(self.named(account).await?.0)
    }

    /// The account a request names, and when it was added: what tells it from
    /// another that gets its id while the request waits ([`Self::still`]).
    pub async fn named(&self, account: Option<&str>) -> Result<(Place, u64), Refusal> {
        let book = self.read_book().await?;
        let id = match account.map(str::trim) {
            None | Some("" | GLOBAL) => book.default(),
            Some(id) => id,
        };
        let entry = book.get(id).ok_or_else(|| unknown_account(id))?;
        Ok((self.place_of(id), entry.created_at_ms))
    }

    /// Whether the account is still the one of `since`. To ask once it is
    /// held.
    pub async fn still(&self, id: &str, since: u64) -> Result<(), Refusal> {
        let book = self.read_book().await?;
        match book.get(id) {
            Some(entry) if entry.created_at_ms == since => Ok(()),
            _ => Err(unknown_account(id)),
        }
    }

    /// Hold `id` over every process, this one too.
    pub async fn hold(&self, id: &str) -> Result<Hold, Refusal> {
        let account = id.to_string();
        let hold = self
            .registry(move |registry| registry.hold(&account))
            .await?;
        hold.ok_or_else(|| {
            Refusal::busy(
                "Another iii on this computer is signing this account in, or renewing its \
                 sign-in: try again in a moment.",
            )
        })
    }

    /// What a worker that was killed left: CLIs that still run, accounts made
    /// for a sign-in. Looked for again now and then: an account that couldn't
    /// be told stays until it can.
    pub async fn sweep(self: &Arc<Self>) {
        {
            let mut swept = locked(&self.swept);
            if swept.is_some_and(|at| at.elapsed() < LOOK_EVERY) {
                return;
            }
            *swept = Some(Instant::now());
        }
        let left = self
            .registry(|registry| Ok(registry.left_behind(now_ms())))
            .await;
        let running = self
            .registry(|registry| Ok(registry.left_running()))
            .await
            .unwrap_or_default();
        let ending = running.into_iter().map(|id| {
            let inner = self.clone();
            tokio::spawn(async move {
                let _one = inner.alone(&id).await;
                // Holding it ends what runs on it.
                drop(inner.hold(&id).await);
            })
        });
        let removed = self
            .registry(|registry| Ok(registry.removed()))
            .await
            .unwrap_or_default();
        let finishing = removed.into_iter().map(|id| {
            let inner = self.clone();
            tokio::spawn(async move { inner.finish(&id).await })
        });
        let mut settling: Vec<_> = left
            .unwrap_or_default()
            .into_iter()
            .map(|(id, token)| {
                let inner = self.clone();
                tokio::spawn(async move { inner.settle_left(&id, &token, now_ms()).await })
            })
            .collect();
        settling.extend(ending);
        settling.extend(finishing);
        let all = async {
            for settled in settling {
                let _ = settled.await;
            }
        };
        let _ = timeout(LIST_WAIT, all).await;
    }

    /// An account made for a sign-in that is over: it stays when it got its
    /// sign-in all the same, goes when it certainly has none, and is left
    /// alone while nobody can tell, something else has it or it waits for
    /// another try beyond `until`.
    pub async fn settle_left(self: &Arc<Self>, id: &str, token: &str, until: u64) {
        let Ok(_one) = self.alone(id).await else {
            return;
        };
        let Ok(hold) = self.hold(id).await else {
            return;
        };
        // Now that nobody else has it: it may be another account by now.
        let left = self
            .registry(move |registry| Ok(registry.left_behind(until)))
            .await
            .unwrap_or_default();
        if !left.iter().any(|(left, made)| left == id && made == token) {
            return;
        }
        let Ok(book) = self.read_book().await else {
            return;
        };
        if book.get(id).is_none() {
            // It was to go already, or was never added: kept now, its folder
            // would be nobody's.
            return self.discard(&hold, id, token, Delete::Everything).await;
        }
        let done = locked(&self.keeps).get(id).is_some_and(|it| it == token);
        let held = match done {
            true => Held::SignIn,
            false => self.identity(&self.place_of(id)).await.held,
        };
        match held {
            Held::Nothing => self.discard(&hold, id, token, Delete::Everything).await,
            Held::SignIn | Held::Refused => {
                let account = id.to_string();
                match self.registry(move |registry| registry.keep(&account)).await {
                    Ok(_) if done => drop(locked(&self.keeps).remove(id)),
                    Ok(_) => {}
                    Err(error) => self.not_written(id, &error),
                }
            }
            Held::Unknown => tracing::warn!(
                family = self.spec.id,
                account = id,
                "the account of an unfinished sign-in stays: nobody can tell what it holds"
            ),
        }
    }

    /// Remove an account made for a sign-in that is over. To call with proof
    /// that nothing in it is lost; it stays while something that may still
    /// run could sign it in. What can't be done now is tried again
    /// ([`Self::sweep`]).
    pub async fn discard(&self, hold: &Hold, id: &str, token: &str, delete: Delete) {
        if hold.may_run() {
            tracing::warn!(
                family = self.spec.id,
                account = id,
                "the account of an unfinished sign-in stays: something of it may still run"
            );
            return;
        }
        let listed = self.read_book().await;
        let listed = listed.is_ok_and(|book| book.get(id).is_some());
        let (account, token) = (id.to_string(), token.to_string());
        let discarded = self
            .registry(move |registry| registry.discard(&account, &token, delete))
            .await;
        let stays = match &discarded {
            Ok(Went::Not | Went::Whole) => None,
            Ok(Went::FolderStays(why)) => Some(why),
            Err(error) => Some(&error.message),
        };
        if let Some(error) = stays {
            tracing::warn!(
                family = self.spec.id,
                account = id,
                error,
                "the account of a sign-in that is over could not be deleted yet"
            );
        }
        if listed && matches!(discarded, Ok(Went::Whole | Went::FolderStays(_))) {
            self.forget(id);
            self.tell(ChangeKind::Accounts, Some(id));
        }
    }

    /// What runs on an account whose folder is to be deleted.
    async fn in_use(self: &Arc<Self>, place: Place) -> Option<String> {
        let in_use = self.ask(self.clocks.answer, |inner| async move {
            inner.harness.in_use(&place).await
        });
        in_use.await.unwrap_or_else(|| {
            Some("Nobody could tell whether something runs on this account: try again.".into())
        })
    }

    /// Delete the folder of an account a person removed, which could not be
    /// deleted then.
    async fn finish(self: &Arc<Self>, id: &str) {
        let Ok(_one) = self.alone(id).await else {
            return;
        };
        let Ok(hold) = self.hold(id).await else {
            return;
        };
        // Somebody may have started the CLI in it since.
        if self.in_use(self.place_of(id)).await.is_some() {
            return;
        }
        let account = id.to_string();
        let finished = self
            .registry(move |registry| registry.finish(&account, &hold))
            .await;
        if let Ok(Went::FolderStays(error)) = finished {
            tracing::warn!(
                family = self.spec.id,
                account = id,
                error,
                "the folder of a removed account is still there"
            );
        }
    }

    /// Whether another account was the default.
    pub async fn make_default(&self, id: &str) -> Result<bool, Refusal> {
        let account = id.to_string();
        let _one = self.making_default.lock().await;
        let moved = self
            .registry(move |registry| registry.set_default(&account))
            .await?;
        {
            let mut last = locked(&self.last_default);
            last.id = Some(id.into());
            last.made += 1;
        }
        if moved {
            self.tell(ChangeKind::Default, Some(id));
        }
        Ok(moved)
    }

    // ── what the accounts are ──

    async fn family(self: &Arc<Self>) -> Family {
        self.sweep().await;
        let installed = self.installed().await;
        let (book, error) = match self.read_book().await {
            Ok(book) => (Some(book), None),
            Err(error) => (None, Some(error)),
        };
        let default = book.as_ref().map(|book| book.default().to_string());
        // At once: a reading of one doesn't hold up the others.
        let reading: Vec<_> = book
            .iter()
            .flat_map(Book::accounts)
            .cloned()
            .map(|entry| {
                let inner = self.clone();
                tokio::spawn(async move { inner.account(entry).await })
            })
            .collect();
        let mut accounts = Vec::with_capacity(reading.len());
        for account in reading {
            accounts.extend(account.await);
        }
        let signed_in = accounts
            .iter()
            .any(|account| account.state != AccountState::SignedOut);
        let (state, detail) = match (&error, installed) {
            (Some(error), _) => (FamilyState::Unavailable, Some(error.message.clone())),
            (None, Err(missing)) => (FamilyState::Install, Some(missing)),
            (None, Ok(())) if !signed_in => (FamilyState::SignIn, None),
            (None, Ok(())) => (FamilyState::Ready, None),
        };
        Family {
            id: self.spec.id.into(),
            name: self.spec.name.into(),
            owner: self.spec.worker.into(),
            state,
            detail,
            runs: self.runs(),
            multi: self.multi(),
            sign_in: self.shapes().to_vec(),
            can: self.can(),
            default,
            revision: self.revision.load(Ordering::SeqCst),
            accounts,
            sign_ins: self.summaries(),
            switch: None,
            rules: None,
            suggestion: None,
            runs_as_root: None,
            error: error.map(|error| FamilyError {
                code: error.code,
                message: error.message,
            }),
        }
    }

    async fn account(self: &Arc<Self>, entry: Entry) -> Account {
        let place = self.place_of(&entry.id);
        let mut identity = self.identity(&place).await;
        if identity.held == Held::Unknown {
            // What was true last is likelier than nothing.
            let known = locked(&self.known).get(&entry.id).cloned();
            identity = known.unwrap_or(identity);
        }
        let usage = match identity.held {
            Held::Nothing => None,
            _ => self.usage(&place, false, None).await,
        };
        let state = account_state(&identity, usage.as_ref(), now_ms());
        Account {
            id: entry.id,
            name: entry.name,
            color: entry.color,
            builtin: place.builtin,
            email: identity.email,
            organization: identity.organization,
            plan: identity.plan,
            tier: identity.tier,
            state,
            token_expired: identity.token_expired.then_some(true),
            usage,
            // The facade's to count.
            used_by: UsedBy::default(),
            folder: place.folder.as_deref().map(tilde),
            shared: None,
        }
    }

    /// The account's usage, read again when the last reading is old. One
    /// that takes long goes on, and the reading before it is answered; its
    /// `turn` is over only when it is.
    async fn usage(
        self: &Arc<Self>,
        place: &Place,
        refresh: bool,
        turn: Option<OwnedSemaphorePermit>,
    ) -> Option<AccountUsage> {
        let every = self.spec.usage_every?;
        let old = if refresh {
            every.min(REFRESH_EVERY)
        } else {
            every
        };
        let reading = locked(&self.readings)
            .entry(place.account.clone())
            .or_default()
            .clone();
        let read = {
            let (inner, place, reading) = (self.clone(), place.clone(), reading.clone());
            tokio::spawn(async move {
                let _turn = turn;
                let mut at = reading.at.lock().await;
                if at.is_none_or(|at| at.elapsed() >= old) {
                    let usage = timeout(READING, inner.harness.usage(&place)).await;
                    if let Ok(usage) = usage {
                        *locked(&reading.usage) = usage;
                    }
                    *at = Some(Instant::now());
                }
            })
        };
        let wait = if refresh { READING } else { LIST_WAIT };
        let _ = timeout(wait, read).await;
        locked(&reading.usage).clone()
    }

    fn last_usage(&self, id: &str) -> Option<AccountUsage> {
        let reading = locked(&self.readings).get(id).cloned()?;
        locked(&reading.usage).clone()
    }

    /// The account is another now, or gone.
    pub fn forget(&self, id: &str) {
        locked(&self.readings).remove(id);
        locked(&self.known).remove(id);
    }

    fn watch(&self) {
        *locked(&self.watched) = Some(Instant::now());
    }

    // ── telling ──

    /// Something about the family changed.
    pub fn tell(&self, change: ChangeKind, account: Option<&str>) {
        self.send(OwnerEvent {
            family: self.spec.id.into(),
            change,
            account: account.map(str::to_string),
            login_id: None,
            state: None,
        });
    }

    pub fn tell_sign_in(&self, account: &str, login_id: &str, state: SignInState) {
        self.send(OwnerEvent {
            family: self.spec.id.into(),
            change: ChangeKind::SignIn,
            account: Some(account.into()),
            login_id: Some(login_id.into()),
            state: Some(state),
        });
    }

    fn send(&self, event: OwnerEvent) {
        self.revision.fetch_add(1, Ordering::SeqCst);
        // Nobody listening is fine.
        let _ = self.changes.send(event);
    }
}

/// The first that applies (D111).
fn account_state(identity: &Identity, usage: Option<&AccountUsage>, now: u64) -> AccountState {
    match identity.held {
        Held::Nothing => AccountState::SignedOut,
        Held::Refused => AccountState::NeedsSignIn,
        _ if usage.is_some_and(|usage| at_limit(usage, now)) => AccountState::AtLimit,
        // Unknown too: signing in over a sign-in that works would lose it,
        // and a run says what is wrong.
        Held::SignIn | Held::Unknown => AccountState::Ok,
    }
}

/// A headline window full with its reset ahead; where usage is counted per
/// group of models, one in every group: another group still runs.
fn at_limit(usage: &AccountUsage, now: u64) -> bool {
    let headline = || usage.windows.iter().filter(|window| window.model.is_none());
    let mut groups: BTreeMap<Option<&str>, bool> = BTreeMap::new();
    for window in headline() {
        let full = window.used_percent >= 100.0
            && window.reset_since_read != Some(true)
            && window.resets_at_ms.is_some_and(|reset| reset > now);
        let group = window.group.as_ref().map(|group| group.id.as_str());
        *groups.entry(group).or_default() |= full;
    }
    !groups.is_empty() && groups.values().all(|full| *full)
}

/// `folder` as people read it, `~` for the home folder.
fn tilde(folder: &Path) -> String {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let home = home.map(PathBuf::from).filter(|home| home.is_absolute());
    match home.and_then(|home| Some(folder.strip_prefix(home).ok()?.to_path_buf())) {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => folder.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{UsageWindow, WindowGroup, WindowKind};

    fn window(used: f64, resets_at_ms: Option<u64>, group: Option<&str>) -> UsageWindow {
        UsageWindow {
            kind: WindowKind::FiveHour,
            model: None,
            group: group.map(|id| WindowGroup {
                id: id.into(),
                name: id.into(),
            }),
            used_percent: used,
            resets_at_ms,
            reset_since_read: None,
        }
    }

    fn state(windows: Vec<UsageWindow>) -> AccountState {
        let usage = AccountUsage {
            as_of_ms: 1,
            windows,
            plan: None,
            extra: None,
            credits: None,
            error: None,
        };
        let identity = Identity {
            held: Held::SignIn,
            ..Identity::default()
        };
        account_state(&identity, Some(&usage), 1_000)
    }

    #[test]
    fn a_full_window_is_at_its_limit_until_it_resets() {
        assert_eq!(
            state(vec![window(100.0, Some(2_000), None)]),
            AccountState::AtLimit
        );
        assert_eq!(
            state(vec![window(100.0, Some(900), None)]),
            AccountState::Ok
        );
        assert_eq!(
            state(vec![window(99.0, Some(2_000), None)]),
            AccountState::Ok
        );
        assert_eq!(state(Vec::new()), AccountState::Ok);
        let opus = UsageWindow {
            model: Some("Opus".into()),
            ..window(100.0, Some(2_000), None)
        };
        assert_eq!(
            state(vec![opus, window(1.0, Some(2_000), None)]),
            AccountState::Ok
        );
    }

    #[test]
    fn with_groups_only_all_of_them_full_is_the_limit() {
        let gemini = window(100.0, Some(2_000), Some("gemini"));
        let other = |used| window(used, Some(2_000), Some("3p"));
        assert_eq!(state(vec![gemini.clone(), other(5.0)]), AccountState::Ok);
        assert_eq!(state(vec![gemini, other(100.0)]), AccountState::AtLimit);
    }

    /// A harness whose sign-ins are what `who` says.
    struct Told {
        root: PathBuf,
        who: Mutex<String>,
    }

    impl Harness for Told {
        fn spec(&self) -> Spec {
            Spec {
                id: "acme",
                name: "Acme",
                worker: "acme-demo",
                runs: &["acme"],
                shapes: &[],
                pin: &[],
                one_store: false,
                // How often it is looked at.
                usage_every: Some(Duration::from_millis(300)),
                expires: Duration::from_secs(900),
                sign_out: false,
                credential: false,
            }
        }

        fn root(&self) -> Option<PathBuf> {
            Some(self.root.clone())
        }

        fn installed(&self) -> Result<(), String> {
            Ok(())
        }

        async fn identity(&self, place: &Place) -> Identity {
            Identity {
                held: Held::SignIn,
                email: place.builtin.then(|| locked(&self.who).clone()),
                ..Identity::default()
            }
        }

        fn command(&self, _: &Place, _: Shape, _: Option<&str>) -> Result<crate::Command, Refusal> {
            Err(not_supported("No sign-in here."))
        }

        fn read(&self, _: Shape, _: &crate::Printed) -> crate::Said {
            crate::Said::Nothing
        }
    }

    #[tokio::test]
    async fn what_somebody_else_changes_is_always_told() {
        let folder = tempfile::tempdir().unwrap();
        let accounts = Accounts::new(Told {
            root: folder.path().join("accounts"),
            who: Mutex::new("ana@studio.example".into()),
        });
        let mut changes = accounts.changes();
        // Its own sign-in or both accounts, in time.
        let mut told = async || {
            let told = async {
                loop {
                    let event = changes.recv().await.unwrap();
                    let whose = event.account.as_deref().unwrap_or(DEFAULT);
                    if (event.change, whose) == (ChangeKind::Accounts, DEFAULT) {
                        return;
                    }
                }
            };
            timeout(Duration::from_secs(20), told).await.is_ok()
        };
        accounts.list(ListRequest::default()).await.unwrap();
        tokio::spawn(accounts.clone().follow(|| false));
        // After the list was read and before the first look.
        *locked(&accounts.harness().who) = "bia@studio.example".into();
        assert!(told().await);
        // In the same moment as a change of this process.
        *locked(&accounts.harness().who) = "eva@studio.example".into();
        let client = AddRequest {
            harness: "acme".into(),
            name: Some("Client".into()),
            color: None,
        };
        accounts.add(client).await.unwrap();
        assert!(told().await);
        accounts.shutdown().await;
    }

    #[test]
    fn a_look_tells_what_changed_and_whose_it_is() {
        let seen = |email: &str, used: u64| Seen {
            default: Some("default".into()),
            accounts: BTreeMap::from([
                ("default".into(), Value::Null),
                ("studio".into(), email.into()),
            ]),
            usage: BTreeMap::from([("studio".into(), used.into())]),
        };
        let before = seen("", 1);
        assert_eq!(before.changes(&seen("", 1)), []);
        let studio = Some("studio".to_string());
        assert_eq!(
            before.changes(&seen("ana@studio.example", 2)),
            [
                (ChangeKind::Accounts, studio.clone()),
                (ChangeKind::Usage, studio)
            ]
        );
    }
}
