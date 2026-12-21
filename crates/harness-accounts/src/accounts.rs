//! One family's accounts, for its owner and its functions: who they are,
//! whether they are signed in, how much of their usage is used, which one is
//! the default. The default is a pointer (D125): it says where new runs go,
//! and moves no file.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::{OnceCell, broadcast, watch};

use crate::harness::{Harness, Held, Identity, Place, Spec};
use crate::registry::{DEFAULT, Entry, GLOBAL, Hold, Registry, unknown_account};
use crate::sign_in::Live;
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
/// How often a person may have an account's usage read (contract §2.2).
const REFRESH_EVERY: Duration = Duration::from_secs(60);
/// The longest one reading may take (contract §1.3: 25 s for a `refresh`).
const READING: Duration = Duration::from_secs(20);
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
}

impl Default for Clocks {
    fn default() -> Self {
        Self {
            page: Duration::from_secs(45),
            check: Duration::from_secs(60),
            linger: Duration::from_secs(60),
            stop: Duration::from_secs(3),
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
    /// Held while a sign-in is started, or an account made for one removed.
    pub starting: tokio::sync::Mutex<()>,
    pub closing: watch::Sender<bool>,
    pub tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    holds: Mutex<HashMap<String, Weak<Hold>>>,
    swept: OnceCell<()>,
    readings: Mutex<HashMap<String, Arc<Reading>>>,
    changes: broadcast::Sender<OwnerEvent>,
    revision: AtomicU64,
    /// A change of the accounts was told: the next look is no news.
    told: AtomicBool,
    watched: Mutex<Option<Instant>>,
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
        Self(Arc::new(Inner {
            registry: Registry::new(harness.root(), spec.name),
            harness,
            spec,
            clocks,
            sign_ins: Mutex::default(),
            starting: tokio::sync::Mutex::default(),
            closing: watch::Sender::new(false),
            tasks: Mutex::default(),
            holds: Mutex::default(),
            swept: OnceCell::new(),
            readings: Mutex::default(),
            changes: broadcast::Sender::new(64),
            // From the clock, so a restarted owner never answers an old one.
            revision: AtomicU64::new(now_ms()),
            told: AtomicBool::new(false),
            watched: Mutex::default(),
        }))
    }

    pub fn harness(&self) -> &H {
        &self.0.harness
    }

    /// What changes from now on, for the owner itself (the models an account
    /// has, a token it keeps).
    pub fn changes(&self) -> broadcast::Receiver<OwnerEvent> {
        self.0.changes.subscribe()
    }

    /// Where the CLI keeps `account`; the default one for `None` and
    /// `global`.
    pub async fn place(&self, account: Option<&str>) -> Result<Place, Refusal> {
        self.0.place(account).await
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
        Ok(ListResponse {
            contract: CONTRACT,
            harnesses: vec![self.0.family().await],
        })
    }

    pub async fn usage_read(
        &self,
        request: UsageReadRequest,
    ) -> Result<UsageReadResponse, Refusal> {
        let inner = &self.0;
        inner.check(request.harness.as_deref())?;
        inner.watch();
        inner.sweep().await;
        let mut accounts = inner.read_book().await?.accounts;
        if let Some(wanted) = given(&request.account) {
            accounts.retain(|entry| entry.id == wanted);
            if accounts.is_empty() {
                return Err(unknown_account(wanted));
            }
        }
        let refresh = request.refresh.unwrap_or(false);
        let mut rows = Vec::with_capacity(accounts.len());
        for entry in accounts {
            let place = inner.place_of(&entry.id);
            let held = inner.harness.identity(&place).await.held;
            let usage = match held {
                Held::Nothing => None,
                _ => inner.usage(&place, refresh).await,
            };
            rows.push(AccountUsageRow {
                id: entry.id,
                usage,
            });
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
        let place = inner.place(Some(&request.account)).await?;
        if inner.harness.identity(&place).await.held == Held::Nothing {
            return Err(Refusal::new(
                "not_signed_in",
                "This account isn't signed in: sign it in first.",
            ));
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
                registry.add(request.name.as_deref(), request.color.as_deref(), false)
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

    /// Refused while it is signing in, and with `delete_files` while
    /// something runs on its folder. Where there is only one account it is
    /// signed out.
    pub async fn remove(&self, request: RemoveRequest) -> Result<RemoveResponse, Refusal> {
        let inner = &self.0;
        inner.check(Some(&request.harness))?;
        let id = request.account.trim().to_string();
        // No sign-in of it starts meanwhile.
        let _one = inner.starting.lock().await;
        let book = inner.read_book().await?;
        if book.get(&id).is_none() {
            return Ok(RemoveResponse { removed: false });
        }
        let signing_in = Refusal::new(
            "signing_in",
            "This account is signing in: cancel that first.",
        );
        if inner.live_on(&id).is_some() {
            return Err(signing_in);
        }
        let place = inner.place_of(&id);
        if !inner.multi() && inner.spec.sign_out {
            let signed_in = inner.harness.identity(&place).await.held != Held::Nothing;
            if signed_in {
                inner.harness.sign_out(&place).await?;
                inner.forget_usage(&id);
                inner.tell(ChangeKind::Accounts, Some(&id));
            }
            return Ok(RemoveResponse { removed: signed_in });
        }
        inner.for_many("be removed")?;
        // Another process's sign-in, too.
        let Ok(hold) = inner.hold(&id).await else {
            return Err(signing_in);
        };
        let delete = request.delete_files.unwrap_or(false);
        if delete
            && !place.builtin
            && book.default != id
            && let Some(why) = inner.harness.in_use(&place).await
        {
            return Err(Refusal {
                code: "in_use".into(),
                ..Refusal::busy(why)
            });
        }
        let removed = {
            let id = id.clone();
            inner
                .registry(move |registry| {
                    let removed = registry.remove(&id, delete);
                    drop(hold);
                    removed
                })
                .await?
        };
        if removed {
            inner.forget_usage(&id);
            inner.tell(ChangeKind::Accounts, Some(&id));
        }
        Ok(RemoveResponse { removed })
    }

    pub async fn credential(
        &self,
        request: CredentialRequest,
    ) -> Result<CredentialResponse, Refusal> {
        let place = self.0.place(Some(&request.account)).await?;
        self.0.harness.credential(&place).await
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
        let mut seen: Option<Seen> = None;
        loop {
            if tokio::time::timeout(every, self.0.closed()).await.is_ok() {
                return;
            }
            let watched = locked(&self.0.watched).is_some_and(|at| at.elapsed() < WATCHED_FOR);
            if !watched && !observed() {
                seen = None;
                continue;
            }
            let told = self.0.told.swap(false, Ordering::SeqCst);
            let family = self.0.family().await;
            if family.state == FamilyState::Unavailable {
                continue;
            }
            let now = Seen::of(&family);
            let changes = seen
                .replace(now.clone())
                .map(|before| before.changes(&now, told))
                .unwrap_or_default();
            for (kind, account) in changes {
                self.0.tell(kind, account.as_deref());
            }
            // Its own news is none next time.
            self.0.told.store(false, Ordering::SeqCst);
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

    /// What `now` has that this has not; the accounts' changes were `told`.
    fn changes(&self, now: &Self, told: bool) -> Vec<(ChangeKind, Option<String>)> {
        let mut changes = Vec::new();
        if !told {
            if let Some(account) = differing(&self.accounts, &now.accounts) {
                changes.push((ChangeKind::Accounts, account));
            }
            if self.default != now.default {
                changes.push((ChangeKind::Default, now.default.clone()));
            }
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

impl<H: Harness> Inner<H> {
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
        tokio::task::spawn_blocking(move || run(&registry))
            .await
            .unwrap_or_else(|_| Err(Refusal::new("failed", "The accounts could not be read.")))
    }

    async fn read_book(&self) -> Result<crate::registry::Book, Refusal> {
        self.registry(Registry::read).await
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
        let book = self.read_book().await?;
        let id = match account.map(str::trim) {
            None | Some("" | GLOBAL) => &book.default,
            Some(id) if book.get(id).is_some() => id,
            Some(id) => return Err(unknown_account(id)),
        };
        Ok(self.place_of(id))
    }

    /// Hold `id` for a sign-in, over every process; in this one, sign-ins of
    /// one account follow each other and share it.
    pub async fn hold(&self, id: &str) -> Result<Arc<Hold>, Refusal> {
        if let Some(hold) = locked(&self.holds).get(id).and_then(Weak::upgrade) {
            return Ok(hold);
        }
        let account = id.to_string();
        let hold = self
            .registry(move |registry| registry.hold(&account))
            .await?;
        let hold = Arc::new(hold.ok_or_else(|| {
            Refusal::busy("Another iii on this computer is signing this account in.")
        })?);
        let mut holds = locked(&self.holds);
        holds.retain(|_, hold| hold.strong_count() > 0);
        holds.insert(id.into(), Arc::downgrade(&hold));
        Ok(hold)
    }

    /// Once: the accounts a worker that stopped in the middle of their
    /// sign-in left. One that got its sign-in all the same stays.
    pub async fn sweep(&self) {
        self.swept
            .get_or_init(|| async {
                let left = self.registry(|registry| Ok(registry.left_behind())).await;
                for (id, hold) in left.unwrap_or_default() {
                    let held = self.harness.identity(&self.place_of(&id)).await.held;
                    let settled = self
                        .registry(move |registry| {
                            let settled = match held {
                                Held::Nothing => registry.discard(&id),
                                _ => registry.keep(&id).map(|_| ()),
                            };
                            drop(hold);
                            settled
                        })
                        .await;
                    if let Err(error) = settled {
                        tracing::warn!(
                            family = self.spec.id,
                            error = error.message,
                            "the account of an unfinished sign-in is still there"
                        );
                    }
                }
            })
            .await;
    }

    /// Whether another account was the default.
    pub async fn make_default(&self, id: &str) -> Result<bool, Refusal> {
        let account = id.to_string();
        let moved = self
            .registry(move |registry| registry.set_default(&account))
            .await?;
        if moved {
            self.tell(ChangeKind::Default, Some(id));
        }
        Ok(moved)
    }

    // ── what the accounts are ──

    async fn family(self: &Arc<Self>) -> Family {
        self.sweep().await;
        let installed = self.harness.installed();
        let (book, error) = match self.read_book().await {
            Ok(book) => (Some(book), None),
            Err(error) => (None, Some(error)),
        };
        let default = book.as_ref().map(|book| book.default.clone());
        // At once: a reading of one doesn't hold up the others.
        let reading: Vec<_> = book
            .map(|book| book.accounts)
            .unwrap_or_default()
            .into_iter()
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
        let identity = self.harness.identity(&place).await;
        let usage = match identity.held {
            Held::Nothing => None,
            _ => self.usage(&place, false).await,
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
    /// that takes long goes on, and the reading before it is answered.
    async fn usage(self: &Arc<Self>, place: &Place, refresh: bool) -> Option<AccountUsage> {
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
                let mut at = reading.at.lock().await;
                if at.is_none_or(|at| at.elapsed() >= old) {
                    let usage = tokio::time::timeout(READING, inner.harness.usage(&place)).await;
                    if let Ok(usage) = usage {
                        *locked(&reading.usage) = usage;
                    }
                    *at = Some(Instant::now());
                }
            })
        };
        let wait = if refresh { READING } else { LIST_WAIT };
        let _ = tokio::time::timeout(wait, read).await;
        locked(&reading.usage).clone()
    }

    pub fn forget_usage(&self, id: &str) {
        locked(&self.readings).remove(id);
    }

    fn watch(&self) {
        *locked(&self.watched) = Some(Instant::now());
    }

    // ── telling ──

    /// Something about the family changed.
    pub fn tell(&self, change: ChangeKind, account: Option<&str>) {
        if matches!(change, ChangeKind::Accounts | ChangeKind::Default) {
            self.told.store(true, Ordering::SeqCst);
        }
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
        Held::SignIn if usage.is_some_and(|usage| at_limit(usage, now)) => AccountState::AtLimit,
        Held::SignIn => AccountState::Ok,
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
        assert_eq!(before.changes(&seen("", 1), false), []);
        let studio = Some("studio".to_string());
        assert_eq!(
            before.changes(&seen("ana@studio.example", 2), false),
            [
                (ChangeKind::Accounts, studio.clone()),
                (ChangeKind::Usage, studio.clone())
            ]
        );
        assert_eq!(
            before.changes(&seen("ana@studio.example", 2), true),
            [(ChangeKind::Usage, studio)]
        );
    }
}
