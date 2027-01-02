//! Claude Code accounts and the usage of Claude Code and Codex
//! (agent-accounts, D1–D19 of the brief; the README's "Claude Code
//! accounts" section is the user-facing account of it).
//!
//! One account is one Claude Code sign-in (G1, G2). The global account's
//! sign-in is in the global slot, `~/.claude` (what plain `claude` uses
//! anywhere); every other account's is in its own folder under the
//! accounts root. Switching the global account swaps sign-ins between the
//! slot and the folders (G3, `slot`), so every Claude Code on the slot goes
//! on with the new account at its next message. The registry
//! (`accounts.json`, D2) names the accounts, says which one is global and
//! holds the rules for it (D14). Usage readings come from Claude Code's
//! usage endpoint per account (D10–D12, from where its sign-in is now, G9)
//! and from what Codex records (D13); they are cached in the worker's cache
//! folder, never with a token.

pub mod background;
pub mod codex;
pub mod codex_home;
pub mod credentials;
pub mod daemon;
pub mod in_use;
pub mod launch;
pub mod lockdir;
pub mod login;
pub mod manage;
pub mod moves;
pub mod oauth;
pub mod outside;
pub mod panes;
pub mod paths;
pub mod project;
pub mod registry;
pub mod renew;
pub mod rules;
pub mod shared;
pub mod slot;
pub mod switch;
pub mod time;
pub mod tmux_env;
pub mod usage;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use crate::model::{
    ClaudeAccount, ClaudeSnapshot, CodexUsage, PendingGlobal, UsageSnapshot, WaitingSession, now_ms,
};
use credentials::{Credentials, Profile, SecretStore};
use paths::ClaudePaths;
use registry::{Registry, Store};
use sha2::{Digest, Sha256};
use usage::{CacheFile, Reading, UsageClient};

/// The account whose sign-in `~/.claude` had when accounts began (G2).
pub const DEFAULT: &str = "default";
/// What a pane that follows the global account is marked with (D4).
pub const GLOBAL: &str = "global";

/// How long the app counts as watching after a `tmux::usage::read` or while
/// the live feed is observed (D12).
pub const WATCH_MS: u64 = 10 * 60_000;
/// How old the global account's reading may get while nobody watches, the
/// rules are on and another account could take over (O1).
pub const UNWATCHED_GLOBAL_EVERY_MS: u64 = 10 * 60_000;
/// How long Codex's records are not looked at again.
const CODEX_EVERY_MS: u64 = 30_000;
/// How long a sign-in read from the Keychain is kept (macOS asks `security`).
const KEYCHAIN_TTL_MS: u64 = 5 * 60_000;
/// How long "is Claude Code here" is kept.
const AVAILABLE_TTL_MS: u64 = 60_000;
/// How often the feed has sign-ins and profiles looked at again (in the
/// background).
const LOAD_EVERY_MS: u64 = 1_000;
/// How long the old account's profile written back over the slot waits
/// before it is put right, for a `/login` that writes the profile first to
/// land its sign-in (P23).
#[cfg(not(test))]
const LOGIN_SETTLE: std::time::Duration = std::time::Duration::from_millis(1500);
#[cfg(test)]
const LOGIN_SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    std::fs::metadata(path)
        .ok()
        .and_then(|meta| Some((meta.modified().ok()?, meta.len())))
}

/// The sign-in last read for an account.
struct CachedCredentials {
    /// Where it was read: the slot (it was global) or its folder.
    on_slot: bool,
    /// Its `.credentials.json` and `.claude.json` when it was read.
    stamps: (Stamp, Stamp),
    read_at_ms: u64,
    value: Result<Option<Credentials>, String>,
    /// Since when it is to be read again on the next load, whatever the
    /// stamps and the Keychain's age say ([`Accounts::reread_credentials`]).
    /// `value` stands until then.
    reread_since: Option<u64>,
}

/// The `.claude.json` last read for an account.
struct CachedProfile {
    on_slot: bool,
    stamp: Stamp,
    value: Option<Profile>,
}

/// What the worker last read about the accounts. Filled by
/// [`Accounts::load_blocking`], which never holds the lock while it reads;
/// the snapshot only looks here.
#[derive(Default)]
struct State {
    credentials: HashMap<String, CachedCredentials>,
    profiles: HashMap<String, CachedProfile>,
    /// A digest of each account's token, in memory only: a new token lifts
    /// the endpoint's refusal (`rejected`), wherever the sign-in lives.
    token_digests: HashMap<String, [u8; 32]>,
    readings: HashMap<String, Reading>,
    readings_loaded: bool,
    codex: Option<(u64, Option<CodexUsage>)>,
    available: Option<(u64, bool)>,
    /// When the global account's current reason to switch was first seen.
    first_seen: HashMap<String, u64>,
    /// When the last load finished; 0 before the first.
    loaded_at_ms: u64,
}

/// What the snapshot needs to know of the panes.
#[derive(Debug, Clone, Default)]
pub struct PaneCounts {
    /// Claude Code panes using each account now (the slot's: the global's).
    pub per_account: HashMap<String, u32>,
    /// Claude Code panes on the slot that are not pinned.
    pub following: u32,
    /// The Claude Code panes on each account's folder that are working or
    /// waiting (what a switch to it waits for, G4).
    pub busy_on_folder: HashMap<String, Vec<String>>,
}

/// The swap this worker made last, for a session that writes the old
/// account's profile back right after it (G3 step 8).
#[derive(Debug, Clone)]
struct RecentSwap {
    from: String,
    to: String,
    at: std::time::Instant,
    /// The chains (`chain_id`) seen in the slot since, all `to`'s: the one
    /// the swap wrote, then any Claude Code renewed it to.
    to_chains: Vec<String>,
}

/// One account as the snapshot needs it.
#[derive(Debug, Clone)]
pub struct AccountView {
    pub id: String,
    pub dir: PathBuf,
    pub signed_in: bool,
    pub token_expired: bool,
}

/// The accounts service: the registry, sign-ins, profiles and readings.
pub struct Accounts {
    paths: Option<ClaudePaths>,
    secrets: Box<dyn SecretStore>,
    keychain: bool,
    client: Option<UsageClient>,
    /// Claude Code's token endpoint, for a renewal (`renew`); `None` in a
    /// sandbox, which never renews.
    oauth: Option<oauth::OAuthClient>,
    /// One renewal per account at a time.
    pub renewals: renew::Renewals,
    /// The Claude Code sessions seen in panes and the spend outside the
    /// Chat (`outside`).
    pub outside: outside::Outside,
    /// `accounts.json`, under a lock of its own (small file work only).
    store: Mutex<Option<Store>>,
    state: Mutex<State>,
    /// One load of sign-ins, profiles and Codex at a time.
    load_gate: Arc<tokio::sync::Mutex<()>>,
    watched_until_ms: AtomicU64,
    /// One round of readings at a time.
    reading: tokio::sync::Mutex<()>,
    /// The panes being moved now (one move at a time each).
    pub moving: moves::Moving,
    /// Some pane may carry `@iii_claude_pending` (§3.7) that no look has
    /// seen yet; true at start so the first look finds those a restart left.
    pending: AtomicBool,
    /// The panes whose move waits for their turn to end, with the Claude
    /// Code process last seen there.
    waiting: Mutex<HashMap<String, Option<u32>>>,
    /// Why the last move of a pane failed, by pane id.
    move_errors: Mutex<HashMap<String, String>>,
    /// One switch of the global account, recovery or move at a time. Work
    /// a caller can drop (a function handler) holds it as a [`Gate`] moved
    /// into a task of its own, so the work, not the call, releases it.
    pub swap_gate: Arc<tokio::sync::Mutex<()>>,
    /// A swap runs now (the slot's `.claude.json` changes under it).
    swapping: AtomicBool,
    /// `~/.claude.json` and the slot's credentials file as last looked at
    /// for a sign-in by hand (G6).
    slot_stamp: Mutex<Option<(Stamp, Stamp)>>,
    recent_swap: Mutex<Option<RecentSwap>>,
    /// The Claude Code processes a switch that waits (G4) waits for, as
    /// last seen; `None` when not known.
    global_waiting: Mutex<Option<Vec<Option<u32>>>>,
    /// The sessions outside tmux on the new account's folder a switch that
    /// waits (G4) waits for, as last listed for that very switch; `None`
    /// when none were listed for it.
    sessions_waiting: Mutex<Option<SessionsWait>>,
    /// How often a switch that waits lists those sessions again, in
    /// milliseconds.
    sessions_every_ms: AtomicU64,
    /// How long a switch that waits goes on waiting while those sessions
    /// can't be listed at all, in milliseconds.
    unlisted_limit_ms: AtomicU64,
    /// The account that was global before a sign-in by hand on the slot
    /// (G6), until its pinned panes follow the new one.
    login_release: Mutex<Option<String>>,
    /// The tries of the switch that waits, after failures that may pass.
    pending_retry: Mutex<Option<PendingRetry>>,
    /// Sign-ins from the app (`tmux::accounts::login_start`).
    pub logins: login::Logins,
}

/// The swap gate held by whoever owns it, a task included.
pub type Gate = tokio::sync::OwnedMutexGuard<()>;

/// How often a switch that waits lists the sessions outside tmux on the
/// new account's folder again (G4): Claude Code is asked, not a file read.
const SESSIONS_EVERY: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a switch that waits goes on waiting while Claude Code can't
/// list those sessions at all (every listing failed, none showed one at
/// work): then it goes on, and `last_switch.sessions_error` says why.
const UNLISTED_LIMIT: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// See [`Accounts::sessions_waiting`].
#[derive(Debug, Clone)]
struct SessionsWait {
    /// The switch that waits: its account and `at_ms`.
    account: String,
    at_ms: u64,
    sessions: Vec<WaitingSession>,
    /// Why they could not be listed.
    error: Option<String>,
    /// Since when every listing failed; `None` once one answered.
    unlisted_since: Option<std::time::Instant>,
    /// When they may be listed again.
    next: std::time::Instant,
}

impl SessionsWait {
    fn of(&self, pending: &registry::PendingSwitch) -> bool {
        self.account == pending.account && self.at_ms == pending.at_ms
    }
}

/// See [`Accounts::pending_retry`].
#[derive(Debug, Clone)]
struct PendingRetry {
    account: String,
    at_ms: u64,
    tries: u32,
    next: std::time::Instant,
}

impl Accounts {
    /// From this process's environment and this platform's sign-in store.
    /// In the worker's own unit tests, a sandbox instead: no test reads
    /// this computer's Claude Code sign-in.
    pub fn from_env() -> Arc<Self> {
        #[cfg(test)]
        {
            let dir = std::env::temp_dir().join(format!(
                "tmux-accounts-sandbox-{}",
                uuid::Uuid::new_v4().simple()
            ));
            Self::sandbox(&dir)
        }
        #[cfg(not(test))]
        Arc::new(Self::new(
            ClaudePaths::from_env(),
            credentials::platform_store(),
            cfg!(target_os = "macos"),
        ))
    }

    /// Accounts that live in `dir` alone, for tests: its own home folder,
    /// `~/.claude`, accounts folder, Codex folder and cache, sign-ins read
    /// from files only (never a Keychain), and a usage client that never
    /// sends anything ([`Accounts::can_fetch`] is false).
    pub fn sandbox(dir: &Path) -> Arc<Self> {
        let home = dir.join("home");
        let vars: HashMap<&str, String> = HashMap::from([
            ("HOME", home.to_string_lossy().into_owned()),
            (
                "III_CLAUDE_HOME",
                home.join(".claude").to_string_lossy().into_owned(),
            ),
            (
                "III_CLAUDE_ACCOUNTS_DIR",
                dir.join("accounts").to_string_lossy().into_owned(),
            ),
            (
                "CODEX_HOME",
                home.join(".codex").to_string_lossy().into_owned(),
            ),
            (
                "XDG_CACHE_HOME",
                dir.join("cache").to_string_lossy().into_owned(),
            ),
        ]);
        let paths = ClaudePaths::from_vars(|key| vars.get(key).cloned(), false);
        let mut accounts = Self::new(paths, Box::new(credentials::FileStore), false);
        accounts.client = None;
        accounts.oauth = None;
        Arc::new(accounts)
    }

    /// `keychain`: sign-ins come from a store that is slow to ask, so they
    /// are kept for a while instead of read on every change.
    pub fn new(paths: Option<ClaudePaths>, secrets: Box<dyn SecretStore>, keychain: bool) -> Self {
        let client = paths
            .as_ref()
            .and_then(|paths| UsageClient::new(&paths.usage_origin));
        let oauth = paths
            .as_ref()
            .and_then(|paths| oauth::OAuthClient::new(&paths.oauth_origin));
        let outside = outside::Outside::new(paths.as_ref());
        let store = paths
            .as_ref()
            .map(|paths| Store::new(paths.registry_file()));
        Self {
            paths,
            secrets,
            keychain,
            client,
            oauth,
            renewals: renew::Renewals::default(),
            outside,
            store: Mutex::new(store),
            state: Mutex::new(State::default()),
            load_gate: Arc::new(tokio::sync::Mutex::new(())),
            watched_until_ms: AtomicU64::new(0),
            reading: tokio::sync::Mutex::new(()),
            moving: moves::Moving::default(),
            pending: AtomicBool::new(true),
            waiting: Mutex::new(HashMap::new()),
            move_errors: Mutex::new(HashMap::new()),
            swap_gate: Arc::new(tokio::sync::Mutex::new(())),
            swapping: AtomicBool::new(false),
            slot_stamp: Mutex::new(None),
            recent_swap: Mutex::new(None),
            global_waiting: Mutex::new(None),
            sessions_waiting: Mutex::new(None),
            sessions_every_ms: AtomicU64::new(SESSIONS_EVERY.as_millis() as u64),
            unlisted_limit_ms: AtomicU64::new(UNLISTED_LIMIT.as_millis() as u64),
            login_release: Mutex::new(None),
            pending_retry: Mutex::new(None),
            logins: login::Logins::default(),
        }
    }

    /// The slot and the folders, with this platform's store.
    /// The swap gate, owned: it can move into a task.
    pub async fn gate(&self) -> Gate {
        self.swap_gate.clone().lock_owned().await
    }

    /// The swap gate if nobody holds it.
    pub fn try_gate(&self) -> Option<Gate> {
        self.swap_gate.clone().try_lock_owned().ok()
    }

    pub fn stores(&self) -> Option<slot::Stores<'_>> {
        self.paths
            .as_ref()
            .map(|paths| slot::Stores::new(paths, self.secrets.as_ref()))
    }

    /// How long a running Claude Code may take to notice a switch (G12).
    pub fn switch_delay_s(&self) -> u32 {
        self.secrets.delay_s()
    }

    pub fn paths(&self) -> Option<&ClaudePaths> {
        self.paths.as_ref()
    }

    /// Whether readings can be asked for at all (a sandbox can't).
    pub fn can_fetch(&self) -> bool {
        self.client.is_some()
    }

    /// The origin readings would be asked from, if any.
    pub fn usage_origin(&self) -> Option<&str> {
        self.client.as_ref().map(UsageClient::origin)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn store(&self) -> std::sync::MutexGuard<'_, Option<Store>> {
        self.store.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The registry (the implicit one without `accounts.json`).
    pub fn registry(&self) -> Registry {
        match self.store().as_mut() {
            Some(store) => store.current(),
            None => Registry::default(),
        }
    }

    /// `accounts.json` exists and reads.
    pub fn managed(&self) -> bool {
        self.store().as_mut().is_some_and(Store::managed)
    }

    /// The registry with its generation (see [`Accounts::update_registry_at`]).
    pub fn registry_at(&self) -> (Registry, u64) {
        match self.store().as_mut() {
            Some(store) => store.current_at(),
            None => (Registry::default(), 0),
        }
    }

    /// Change the registry and save it.
    pub fn update_registry<T>(
        &self,
        change: impl FnOnce(&mut Registry) -> Result<T, String>,
    ) -> Result<T, String> {
        self.update_registry_at(|registry, _| change(registry))
    }

    /// [`Accounts::update_registry_at`] for async code: waiting for another
    /// process's change sleeps the task, never the thread.
    pub async fn update_registry_at_async<T>(
        &self,
        change: impl FnOnce(&mut Registry, u64) -> Result<T, String>,
    ) -> Result<T, String> {
        let Some(file) = self.paths.as_ref().map(ClaudePaths::registry_file) else {
            return Err("This computer's user has no home folder for Claude Code accounts.".into());
        };
        let lock = registry::FileLock::take_async(&Store::lock_path(&file)).await?;
        match self.store().as_mut() {
            Some(store) => store.update_locked(&lock, |registry, generation| {
                self.bring_to_slot(registry);
                change(registry, generation)
            }),
            None => Err("This computer's user has no home folder for Claude Code accounts.".into()),
        }
    }

    /// Change the registry and save it; `change` gets the generation of
    /// the registry it changes, to refuse when it is not the one a decision
    /// was made on. The lock against other processes is taken before the
    /// store's mutex, so waiting for it never holds up a reader here.
    pub fn update_registry_at<T>(
        &self,
        change: impl FnOnce(&mut Registry, u64) -> Result<T, String>,
    ) -> Result<T, String> {
        let Some(file) = self.paths.as_ref().map(ClaudePaths::registry_file) else {
            return Err("This computer's user has no home folder for Claude Code accounts.".into());
        };
        let lock = registry::FileLock::take(&Store::lock_path(&file))?;
        match self.store().as_mut() {
            Some(store) => store.update_locked(&lock, |registry, generation| {
                self.bring_to_slot(registry);
                change(registry, generation)
            }),
            None => Err("This computer's user has no home folder for Claude Code accounts.".into()),
        }
    }

    /// A registry about to be written, brought to the global slot (G11):
    /// one of 0.3.0 (no `slot_version`) takes the account whose sign-in the
    /// slot holds for global (`last_switch` reason `upgrade` when that
    /// changes it), and `default` gets its folder, sharing everything. A new
    /// registry gets `default`'s folder too, with the slot's record.
    fn bring_to_slot(&self, registry: &mut Registry) {
        let Some(stores) = self.stores() else {
            return;
        };
        if registry.slot_version < registry::SLOT_VERSION {
            let slot_uuid = stores.uuid(&slot::Place::Slot);
            let holder = slot_uuid.as_ref().and_then(|uuid| {
                registry
                    .accounts
                    .iter()
                    .filter(|entry| entry.id != DEFAULT)
                    .find(|entry| {
                        stores.uuid(&slot::Place::Folder(entry.id.clone())).as_ref() == Some(uuid)
                    })
                    .map(|entry| entry.id.clone())
            });
            let global = holder.unwrap_or_else(|| DEFAULT.to_string());
            if registry.global != global {
                tracing::info!(from = %registry.global, to = %global, "the global account is the slot's sign-in now");
                registry.last_switch = Some(crate::model::AccountSwitch {
                    from: registry.global.clone(),
                    to: global.clone(),
                    reason: Some("upgrade".into()),
                    auto: false,
                    following: 0,
                    restarted: Vec::new(),
                    after_turn: Vec::new(),
                    at_ms: now_ms(),
                    back_at_ms: None,
                    sessions_error: None,
                });
                registry.global = global;
            }
            if let Some(entry) = registry.get_mut(DEFAULT)
                && entry.shared.is_empty()
            {
                entry.shared = shared::GROUPS.iter().map(|g| g.to_string()).collect();
            }
            registry.slot_version = registry::SLOT_VERSION;
        }
        let dir = stores.paths.account_dir(DEFAULT);
        if !dir.is_dir() {
            let groups = registry
                .get(DEFAULT)
                .map(|entry| entry.shared.clone())
                .unwrap_or_default();
            // The slot's record is default's only while default is global.
            let identity = registry.global == DEFAULT;
            if let Err(error) = slot::seed_folder(stores.paths, DEFAULT, &groups, identity) {
                tracing::warn!(%error, "the default account's folder was not made");
            }
        }
    }

    /// `accounts.json` is one of 0.3.0 (G11), or the default account's
    /// folder is missing: [`Accounts::upgrade`] has work to do.
    pub fn needs_upgrade(&self) -> bool {
        let Some(paths) = self.paths.as_ref() else {
            return false;
        };
        self.managed()
            && (self.registry().slot_version < registry::SLOT_VERSION
                || !paths.account_dir(DEFAULT).is_dir())
    }

    /// Bring `accounts.json` to the slot (G11) by writing it.
    pub fn upgrade(&self) -> Result<(), String> {
        self.update_registry(|_| Ok(()))
    }

    /// The `CLAUDE_CONFIG_DIR` of account `id`'s folder (G5).
    pub fn env_dir(&self, id: &str) -> Option<String> {
        self.paths
            .as_ref()
            .map(|paths| paths.account_dir(id).to_string_lossy().into_owned())
    }

    /// Where account `id`'s sign-in is now: the slot for the global one.
    pub fn place_of(registry: &Registry, id: &str) -> slot::Place {
        if registry.global == id {
            slot::Place::Slot
        } else {
            slot::Place::Folder(id.to_string())
        }
    }

    /// Where a Claude Code whose config folder is `dir` runs: the slot, a
    /// registered account's folder, else `None`.
    pub fn place_of_dir(&self, registry: &Registry, dir: &Path) -> Option<slot::Place> {
        let paths = self.paths.as_ref()?;
        if paths.is_slot_dir(dir) {
            return Some(slot::Place::Slot);
        }
        registry
            .accounts
            .iter()
            .find(|entry| paths::same_dir(dir, &paths.account_dir(&entry.id)))
            .map(|entry| slot::Place::Folder(entry.id.clone()))
    }

    /// The account a Claude Code whose config folder is `dir` uses: the
    /// global one on the slot, a registered id on its folder, else `None`
    /// (D5, G12).
    pub fn account_of_dir(&self, registry: &Registry, dir: &Path) -> Option<String> {
        match self.place_of_dir(registry, dir)? {
            slot::Place::Slot => Some(registry.global.clone()),
            slot::Place::Folder(id) => Some(id),
        }
    }

    /// A look found a pane with a pending move, or the worker started:
    /// the next pending round looks at every pane once.
    pub fn note_pending(&self) {
        self.pending.store(true, Ordering::Relaxed);
    }

    /// Whether every pane should be looked at for pending moves, clearing
    /// the flag.
    pub fn take_pending(&self) -> bool {
        self.pending.swap(false, Ordering::Relaxed)
    }

    /// The Claude Code processes the switch that waits waits for (G4).
    /// `None` (it waits no more, or nothing is known) forgets the sessions
    /// outside tmux it waited for too.
    pub fn note_global_waiting(&self, pids: Option<Vec<Option<u32>>>) {
        if pids.is_none() {
            self.forget_sessions_waiting();
        }
        *self
            .global_waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = pids;
    }

    /// The sessions running on account `id`'s folder outside tmux
    /// ([`background::list`]): the Chat's conversations on that account, any
    /// `claude --bg` started there by hand, Claude Code in a terminal.
    pub async fn background_sessions(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<Vec<background::Row>, String> {
        self.background_sessions_within(id, background::LIST_TIMEOUT)
            .await
    }

    /// [`Accounts::background_sessions`] that must answer within `timeout`.
    /// A folder that is not [`Accounts::listable`] lists none, and Claude
    /// Code is not run there.
    pub async fn background_sessions_within(
        self: &Arc<Self>,
        id: &str,
        timeout: std::time::Duration,
    ) -> Result<Vec<background::Row>, String> {
        let Some(paths) = self.paths.as_ref() else {
            return Ok(Vec::new());
        };
        if !self.listable(id).await {
            return Ok(Vec::new());
        }
        background::list(
            self.logins.claude_with_env(),
            &paths.home,
            &paths.account_dir(id),
            timeout,
        )
        .await
    }

    /// Whether Claude Code may be asked for the sessions on account `id`'s
    /// folder: it holds a sign-in (nothing of a folder without one moves in
    /// a switch, and a switch to it is refused) and its `.claude.json` (a
    /// listing on a folder without one writes a first one there). Read now.
    pub async fn listable(self: &Arc<Self>, id: &str) -> bool {
        let (this, id) = (self.clone(), id.to_string());
        tokio::task::spawn_blocking(move || {
            this.paths()
                .is_some_and(|paths| paths.account_json(&id).is_file())
                && this.folder_signed_in(&id)
        })
        .await
        .unwrap_or(false)
    }

    /// The switch that waits (`pending`) waits for `sessions` on its
    /// account's folder, or for them to be listed at all (`error`): listed
    /// again once [`Accounts::sessions_look_due`]. A failed listing keeps
    /// the time the listings started failing; one that answered clears it.
    pub fn note_sessions_waiting(
        &self,
        pending: &registry::PendingSwitch,
        sessions: Vec<WaitingSession>,
        error: Option<String>,
    ) {
        let every =
            std::time::Duration::from_millis(self.sessions_every_ms.load(Ordering::Relaxed));
        let now = std::time::Instant::now();
        let mut slot = self
            .sessions_waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let since = slot
            .as_ref()
            .filter(|wait| wait.of(pending))
            .and_then(|wait| wait.unlisted_since);
        let unlisted_since = (error.is_some() && sessions.is_empty()).then(|| since.unwrap_or(now));
        *slot = Some(SessionsWait {
            account: pending.account.clone(),
            at_ms: pending.at_ms,
            sessions,
            error,
            unlisted_since,
            next: now + every,
        });
    }

    /// The sessions the switch that waits waits for are forgotten (it is
    /// over, or another replaced it).
    pub fn forget_sessions_waiting(&self) {
        *self
            .sessions_waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Whether the sessions the switch that waits (`pending`) waits for may
    /// be listed again: none were listed for it yet, none held it when they
    /// were (only panes do, looked at first), or their next look is due.
    pub fn sessions_look_due(&self, pending: &registry::PendingSwitch) -> bool {
        self.sessions_waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|wait| wait.of(pending))
            .filter(|wait| !wait.sessions.is_empty() || wait.error.is_some())
            .is_none_or(|wait| std::time::Instant::now() >= wait.next)
    }

    /// The sessions the switch that waits (`pending`) waits for, and why
    /// they could not be listed, as last noted for it.
    pub fn sessions_waiting(
        &self,
        pending: &registry::PendingSwitch,
    ) -> (Vec<WaitingSession>, Option<String>) {
        self.sessions_waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|wait| wait.of(pending))
            .map(|wait| (wait.sessions.clone(), wait.error.clone()))
            .unwrap_or_default()
    }

    /// Whether the sessions the switch that waits to make `account` global
    /// (since `at_ms`) waits for could not be listed at all for too long
    /// ([`UNLISTED_LIMIT`]).
    pub fn unlisted_too_long(&self, account: &str, at_ms: u64) -> bool {
        let limit =
            std::time::Duration::from_millis(self.unlisted_limit_ms.load(Ordering::Relaxed));
        self.sessions_waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|wait| wait.account == account && wait.at_ms == at_ms)
            .and_then(|wait| wait.unlisted_since)
            .is_some_and(|since| since.elapsed() >= limit)
    }

    /// List the sessions a switch waits for every `every` instead of every
    /// 10 seconds (tests).
    pub fn set_sessions_every(&self, every: std::time::Duration) {
        self.sessions_every_ms
            .store(every.as_millis() as u64, Ordering::Relaxed);
    }

    /// Go on with a switch whose sessions can't be listed after `limit`
    /// instead of 5 minutes (tests).
    pub fn set_unlisted_limit(&self, limit: std::time::Duration) {
        self.unlisted_limit_ms
            .store(limit.as_millis() as u64, Ordering::Relaxed);
    }

    /// See [`Accounts::note_global_waiting`].
    pub fn global_waiting(&self) -> Option<Vec<Option<u32>>> {
        self.global_waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// `pane`'s move waits for its turn; `claude_pid` runs there.
    pub fn note_waiting(&self, pane: &str, claude_pid: Option<u32>) {
        self.waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(pane.to_string(), claude_pid);
    }

    /// The panes whose move waits, with their Claude Code process.
    pub fn waiting(&self) -> Vec<(String, Option<u32>)> {
        let mut out: Vec<_> = self
            .waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(pane, pid)| (pane.clone(), *pid))
            .collect();
        out.sort();
        out
    }

    pub fn forget_waiting(&self, pane: &str) {
        self.waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(pane);
    }

    /// The last move of `pane` failed with `error`.
    pub fn note_move_error(&self, pane: &str, error: &str) {
        self.move_errors
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(pane.to_string(), error.to_string());
    }

    /// `pane`'s account changed again: its last failure is old news.
    pub fn clear_move_error(&self, pane: &str) {
        self.move_errors
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(pane);
    }

    /// Why the last move of each pane failed; panes not in `alive` are
    /// dropped.
    pub fn move_errors(&self, alive: &std::collections::HashSet<&str>) -> HashMap<String, String> {
        let mut errors = self.move_errors.lock().unwrap_or_else(|p| p.into_inner());
        errors.retain(|pane, _| alive.contains(pane.as_str()));
        errors.clone()
    }

    /// The app looked at usage just now (D12).
    pub fn mark_watched(&self) {
        self.watched_until_ms
            .fetch_max(now_ms() + WATCH_MS, Ordering::Relaxed);
    }

    pub fn watched(&self, now_ms: u64) -> bool {
        self.watched_until_ms.load(Ordering::Relaxed) > now_ms
    }

    /// Whether the worker may read usage while nobody watches (O1):
    /// `accounts.json` exists and another account than the global one is
    /// signed in, so a switch could happen. With one account, never.
    pub fn may_read_unwatched(&self) -> bool {
        if !self.managed() {
            return false;
        }
        let (registry, views) = self.views();
        views
            .iter()
            .any(|view| view.id != registry.global && view.signed_in)
    }

    fn read_cache_file(&self) -> HashMap<String, Reading> {
        let Some(file) = self.paths.as_ref().and_then(|p| p.cache_file.clone()) else {
            return HashMap::new();
        };
        std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<CacheFile>(&text).ok())
            .map(|cache| cache.claude)
            .unwrap_or_default()
    }

    /// The readings, from the cache file the first time. Blocking.
    fn ensure_readings(&self) {
        if self.lock().readings_loaded {
            return;
        }
        let read = self.read_cache_file();
        let mut state = self.lock();
        if !state.readings_loaded {
            state.readings = read;
            state.readings_loaded = true;
        }
    }

    fn save_readings(&self, readings: &HashMap<String, Reading>) {
        let Some(file) = self.paths.as_ref().and_then(|p| p.cache_file.clone()) else {
            return;
        };
        let cache = CacheFile {
            claude: readings.clone(),
        };
        if let Err(error) = registry::write_atomic(&file, &cache) {
            tracing::debug!(%error, "usage cache not saved");
        }
    }

    /// Read account `id`'s sign-in again on the next load, whatever its
    /// files' stamps and the Keychain's age say: Claude Code just started
    /// on it (and may renew its token), or someone signs it in. What was
    /// read stands until then: an account a pane just moved to still counts
    /// as signed in for the next pane of the same switch.
    pub fn reread_credentials(&self, id: &str) {
        if let Some(cached) = self.lock().credentials.get_mut(id) {
            cached.reread_since = Some(now_ms());
        }
    }

    /// Forget all about account `id`, which was removed.
    fn forget(&self, id: &str) {
        self.ensure_readings();
        let readings = {
            let mut state = self.lock();
            state.credentials.remove(id);
            state.profiles.remove(id);
            state.token_digests.remove(id);
            state.readings.remove(id);
            state.readings.clone()
        };
        self.save_readings(&readings);
    }

    fn claude_on_path() -> bool {
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|dir| {
                let candidate = dir.join("claude");
                std::fs::metadata(&candidate)
                    .map(|meta| {
                        use std::os::unix::fs::PermissionsExt;
                        meta.is_file() && meta.permissions().mode() & 0o111 != 0
                    })
                    .unwrap_or(false)
            })
        })
    }

    /// Read what the snapshot shows (M2): the sign-ins whose files changed
    /// (from a Keychain, at most every five minutes), the `.claude.json`
    /// files that changed, Codex's records every 30 seconds and whether
    /// Claude Code is here. Blocking, slow at times (`security` waits for a
    /// locked Keychain; Codex's records can be large), so the state lock is
    /// only taken to see what is due and to store what was read.
    pub fn load_blocking(&self) {
        self.load_blocking_for(None);
    }

    /// [`Accounts::load_blocking`] for the accounts in `only` alone (their
    /// sign-ins and profiles: what a move to one of them needs, nothing
    /// else, no Codex), or for everything with `None`.
    fn load_blocking_for(&self, only: Option<&[String]>) {
        let Some(paths) = self.paths.clone() else {
            self.lock().loaded_at_ms = now_ms();
            return;
        };
        self.ensure_readings();
        let registry = self.registry();
        let now = now_ms();
        let (known_credentials, known_profiles, codex_due, available_due) = {
            let state = self.lock();
            let credentials: HashMap<String, (bool, (Stamp, Stamp), u64, bool)> = state
                .credentials
                .iter()
                .map(|(id, cached)| {
                    let reread = cached.reread_since.is_some();
                    (
                        id.clone(),
                        (cached.on_slot, cached.stamps, cached.read_at_ms, reread),
                    )
                })
                .collect();
            let profiles: HashMap<String, (bool, Stamp)> = state
                .profiles
                .iter()
                .map(|(id, cached)| (id.clone(), (cached.on_slot, cached.stamp)))
                .collect();
            let codex_due = only.is_none()
                && state
                    .codex
                    .as_ref()
                    .is_none_or(|(at, _)| now.saturating_sub(*at) >= CODEX_EVERY_MS);
            let available_due = only.is_none()
                && state
                    .available
                    .is_none_or(|(at, _)| now.saturating_sub(at) >= AVAILABLE_TTL_MS);
            (credentials, profiles, codex_due, available_due)
        };
        let mut credentials = Vec::new();
        let mut profiles = Vec::new();
        let wanted = |id: &str| only.is_none_or(|ids| ids.iter().any(|wanted| wanted == id));
        let stores = slot::Stores::new(&paths, self.secrets.as_ref());
        for entry in registry.accounts.iter().filter(|entry| wanted(&entry.id)) {
            // From where its sign-in is now (G9): the slot for the global.
            let place = Self::place_of(&registry, &entry.id);
            let on_slot = place == slot::Place::Slot;
            let dir = stores.dir(&place);
            let json = stores.json(&place);
            let stamps = (
                stamp(&dir.join(credentials::CREDENTIALS_FILE)),
                stamp(&json),
            );
            let fresh =
                known_credentials
                    .get(&entry.id)
                    .is_some_and(|(was_on_slot, seen, at, reread)| {
                        !reread
                            && *was_on_slot == on_slot
                            && *seen == stamps
                            && (!self.keychain || now.saturating_sub(*at) < KEYCHAIN_TTL_MS)
                    });
            if !fresh {
                let value = stores
                    .read(&place)
                    .map(|raw| raw.as_ref().map(credentials::credentials_of));
                credentials.push((entry.id.clone(), on_slot, stamps, value));
            }
            let profile_stamp = stamps.1;
            if known_profiles.get(&entry.id) != Some(&(on_slot, profile_stamp)) {
                let value = profile_stamp
                    .and_then(|_| std::fs::read_to_string(&json).ok())
                    .and_then(|text| credentials::parse_profile(&text));
                profiles.push((entry.id.clone(), on_slot, profile_stamp, value));
            }
        }
        let codex = codex_due.then(|| codex::read(&paths.codex_home));
        let available = available_due.then(|| Self::claude_on_path() || paths.claude_home.is_dir());

        let mut state = self.lock();
        for (id, on_slot, stamps, value) in credentials {
            let digest = value
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .and_then(|c| c.token.as_ref())
                .map(|token| -> [u8; 32] { Sha256::digest(token.expose().as_bytes()).into() });
            // A new token (or the first look since the worker started) is
            // worth asking the endpoint again.
            if state.token_digests.get(&id).copied() != digest
                && let Some(reading) = state.readings.get_mut(&id)
            {
                reading.rejected = false;
            }
            match digest {
                Some(digest) => state.token_digests.insert(id.clone(), digest),
                None => state.token_digests.remove(&id),
            };
            // Asked to read it again after this load began: what was read
            // here may be older than that.
            let reread_since = state
                .credentials
                .get(&id)
                .and_then(|cached| cached.reread_since)
                .filter(|since| *since >= now);
            state.credentials.insert(
                id,
                CachedCredentials {
                    on_slot,
                    stamps,
                    read_at_ms: now,
                    value,
                    reread_since,
                },
            );
        }
        for (id, on_slot, stamp, value) in profiles {
            state.profiles.insert(
                id,
                CachedProfile {
                    on_slot,
                    stamp,
                    value,
                },
            );
        }
        if let Some(codex) = codex {
            state.codex = Some((now, codex));
        }
        if let Some(available) = available {
            state.available = Some((now, available));
        }
        let ids: std::collections::HashSet<&str> =
            registry.accounts.iter().map(|e| e.id.as_str()).collect();
        state.credentials.retain(|id, _| ids.contains(id.as_str()));
        state.profiles.retain(|id, _| ids.contains(id.as_str()));
        if only.is_none() {
            state.loaded_at_ms = now_ms();
        }
    }

    /// The sign-ins of `ids` alone, read now off the async threads: what an
    /// explicit move or switch to one of them needs (D9), even with nobody
    /// watching, without reading every account (or Codex).
    pub async fn load_accounts_now(self: &Arc<Self>, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        let _gate = self.load_gate.lock().await;
        let this = self.clone();
        let _ = tokio::task::spawn_blocking(move || this.load_blocking_for(Some(&ids))).await;
    }

    /// Load now, off the async threads, and wait for it.
    pub async fn load_now(self: &Arc<Self>) {
        let _gate = self.load_gate.lock().await;
        let this = self.clone();
        let _ = tokio::task::spawn_blocking(move || this.load_blocking()).await;
    }

    /// Whether the worker may read anything local about the accounts now
    /// (sign-in files, the Keychain, profiles, Codex's records): someone
    /// watches, or another signed-in account could take over (O1). With
    /// neither, and without `accounts.json`, nothing is read at all.
    pub fn may_load(&self, now_ms: u64) -> bool {
        self.watched(now_ms) || self.may_read_unwatched()
    }

    /// Load in the background when the last load is a second old (the
    /// first time, wait for it): the feed never waits for a Keychain. Only
    /// while [`Accounts::may_load`]; otherwise the caches are left as they
    /// are.
    pub async fn load_soon(self: &Arc<Self>) {
        if !self.may_load(now_ms()) {
            return;
        }
        let loaded_at = self.lock().loaded_at_ms;
        if loaded_at == 0 {
            self.load_now().await;
            return;
        }
        if now_ms().saturating_sub(loaded_at) < LOAD_EVERY_MS {
            return;
        }
        if let Ok(gate) = self.load_gate.clone().try_lock_owned() {
            let this = self.clone();
            tokio::spawn(async move {
                let _ = tokio::task::spawn_blocking(move || this.load_blocking()).await;
                drop(gate);
            });
        }
    }

    fn cached_credentials(state: &State, id: &str) -> Result<Option<Credentials>, String> {
        state
            .credentials
            .get(id)
            .map(|cached| cached.value.clone())
            .unwrap_or(Ok(None))
    }

    /// The email account `id` was last seen signed in with.
    pub fn email_of(&self, id: &str) -> Option<String> {
        self.lock()
            .profiles
            .get(id)
            .and_then(|cached| cached.value.as_ref())
            .and_then(|profile| profile.email.clone())
            .filter(|email| !email.is_empty())
    }

    /// Whether account `id` is signed in, as last loaded.
    pub fn is_signed_in(&self, id: &str) -> bool {
        Self::cached_credentials(&self.lock(), id)
            .ok()
            .flatten()
            .is_some_and(|c| c.signed_in())
    }

    /// Every account with what the worker last loaded of it.
    pub fn views(&self) -> (Registry, Vec<AccountView>) {
        let now = now_ms();
        let registry = self.registry();
        let Some(paths) = self.paths.clone() else {
            return (registry, Vec::new());
        };
        let state = self.lock();
        let views = registry
            .accounts
            .iter()
            .map(|entry| {
                let credentials = Self::cached_credentials(&state, &entry.id).ok().flatten();
                let rejected = state.readings.get(&entry.id).is_some_and(|r| r.rejected);
                AccountView {
                    id: entry.id.clone(),
                    dir: paths.account_dir(&entry.id),
                    signed_in: credentials.as_ref().is_some_and(Credentials::signed_in),
                    token_expired: credentials.as_ref().is_some_and(|c| c.expired(now)) || rejected,
                }
            })
            .collect();
        (registry, views)
    }

    /// The usage part of the feed, from what was last loaded (no file is
    /// read here), with what `panes` says of the Claude Code panes.
    pub fn snapshot(&self, panes: &PaneCounts) -> UsageSnapshot {
        let now = now_ms();
        let managed = self.managed();
        let registry = self.registry();
        let mut state = self.lock();
        let available = state.available.is_some_and(|(_, value)| value);
        let codex = state
            .codex
            .as_ref()
            .and_then(|(_, usage)| usage.clone())
            .map(|mut usage| {
                codex::settle(&mut usage, now);
                usage
            });
        let mut accounts = Vec::new();
        if let Some(paths) = self.paths.clone() {
            for entry in &registry.accounts {
                let credentials = Self::cached_credentials(&state, &entry.id);
                let profile = state
                    .profiles
                    .get(&entry.id)
                    .and_then(|cached| cached.value.clone());
                let reading = state.readings.entry(entry.id.clone()).or_default();
                if let Some((at, value)) = profile.as_ref().and_then(|p| p.cached_usage.clone()) {
                    reading.adopt(usage::parse_usage(&value, at));
                }
                let reading = reading.clone();
                let signed = credentials.as_ref().ok().cloned().flatten();
                let signed_in = signed.as_ref().is_some_and(Credentials::signed_in);
                let token_expired =
                    signed.as_ref().is_some_and(|c| c.expired(now)) || reading.rejected;
                // Without a good reading, a failed attempt still says why.
                let mut usage = reading.usage.clone().or_else(|| {
                    reading.error.as_ref().map(|_| crate::model::ClaudeUsage {
                        five_hour: None,
                        week: None,
                        week_opus: None,
                        week_sonnet: None,
                        week_models: Vec::new(),
                        extra: None,
                        as_of_ms: reading.attempted_at_ms,
                        error: None,
                    })
                });
                if let Some(usage) = usage.as_mut() {
                    usage::settle(usage, now);
                    usage.error = match (&credentials, signed_in, token_expired) {
                        (Err(_), _, _) => Some("unreadable".to_string()),
                        (_, false, _) => Some("not_signed_in".to_string()),
                        (_, true, true) => Some("token_expired".to_string()),
                        _ => reading.error.clone(),
                    };
                }
                // Its folder (G12); without `accounts.json` there is no
                // folder, and the one account is the slot.
                let dir = if managed {
                    paths.account_dir(&entry.id)
                } else {
                    paths.claude_home.clone()
                };
                accounts.push(ClaudeAccount {
                    id: entry.id.clone(),
                    name: entry.name.clone(),
                    color: entry.color.clone(),
                    dir: dir.to_string_lossy().into_owned(),
                    dir_display: paths.display(&dir),
                    is_default: entry.id == DEFAULT,
                    email: profile.as_ref().and_then(|p| p.email.clone()),
                    organization: profile.as_ref().and_then(|p| p.organization.clone()),
                    plan: credentials::plan(signed.as_ref(), profile.as_ref()),
                    tier: signed
                        .as_ref()
                        .and_then(|c| c.rate_limit_tier.clone())
                        .or_else(|| profile.as_ref().and_then(|p| p.rate_limit_tier.clone())),
                    signed_in,
                    token_expired: signed_in && token_expired,
                    sign_in_refused: signed
                        .as_ref()
                        .and_then(|c| c.refresh.as_ref())
                        .is_some_and(|refresh| self.renewals.is_dead(refresh)),
                    shared: entry.shared.clone(),
                    panes: panes.per_account.get(&entry.id).copied().unwrap_or(0),
                    usage,
                });
            }
        }
        let rules = registry.rules.clone();
        let suggestion = rules::suggestion(
            &registry,
            &accounts,
            panes.following,
            now,
            &mut state.first_seen,
        );
        let pending_global = registry.pending_global.as_ref().map(|pending| {
            let (waiting_for_sessions, sessions_error) = self.sessions_waiting(pending);
            PendingGlobal {
                account: pending.account.clone(),
                by: pending.by.clone(),
                waiting_for: panes
                    .busy_on_folder
                    .get(&pending.account)
                    .cloned()
                    .unwrap_or_default(),
                waiting_for_sessions,
                sessions_error,
                at_ms: pending.at_ms,
            }
        });
        UsageSnapshot {
            claude: ClaudeSnapshot {
                available,
                managed,
                global: registry.global.clone(),
                runs_as_root: runs_as_root(),
                accounts,
                rules,
                suggestion,
                last_switch: registry.last_switch.clone(),
                global_history: registry.global_history.clone(),
                pending_global,
                switch_delay_s: self.switch_delay_s(),
                logins: self.logins.entries(now),
            },
            codex,
            generated_at_ms: now,
        }
    }

    /// Read the usage of `ids` (every account when `None`) whose readings
    /// are due: older than five minutes, or than one with `force` (D12).
    /// Accounts without a sign-in, or whose sign-in expired, are not asked
    /// (D11). Returns whether any reading changed.
    pub async fn refresh(self: &Arc<Self>, ids: Option<&[String]>, force: bool) -> bool {
        let Some(client) = self.client.clone() else {
            return false;
        };
        let _round = self.reading.lock().await;
        // The sign-ins as they are now (a login may have just finished).
        self.load_now().await;
        let now = now_ms();
        let registry = self.registry();
        let mut asks = Vec::new();
        {
            let mut state = self.lock();
            for entry in &registry.accounts {
                if ids.is_some_and(|ids| !ids.contains(&entry.id)) {
                    continue;
                }
                let Ok(Some(credentials)) = Self::cached_credentials(&state, &entry.id) else {
                    continue;
                };
                let Some(token) = credentials.token.clone() else {
                    continue;
                };
                let reading = state.readings.entry(entry.id.clone()).or_default();
                if credentials.expired(now) || reading.rejected || !reading.due(now, force) {
                    continue;
                }
                let digest: [u8; 32] = Sha256::digest(token.expose().as_bytes()).into();
                asks.push((entry.id.clone(), entry.created_at_ms, token, digest));
            }
        }
        if asks.is_empty() {
            return false;
        }
        let mut tasks = tokio::task::JoinSet::new();
        for (id, created_at_ms, token, digest) in asks {
            let client = client.clone();
            tasks.spawn(async move {
                let outcome = client.fetch(&token).await;
                (id, created_at_ms, digest, outcome)
            });
        }
        let mut results = Vec::new();
        while let Some(joined) = tasks.join_next().await {
            if let Ok(result) = joined {
                results.push(result);
            }
        }
        let now = now_ms();
        // An account removed (or removed and added again) while it was
        // asked keeps no reading of the old one.
        let registry = self.registry();
        let readings = {
            let mut state = self.lock();
            for (id, created_at_ms, digest, outcome) in results {
                if registry.get(&id).map(|entry| entry.created_at_ms) != Some(created_at_ms) {
                    continue;
                }
                // Signed in again while it was asked: an answer about the
                // old token (a late 401 above all) says nothing of the new
                // one, which the next round asks about.
                if state.token_digests.get(&id) != Some(&digest) {
                    continue;
                }
                if let Err(error) = &outcome {
                    tracing::info!(account = %id, error = %error.word(), "usage not read");
                }
                state
                    .readings
                    .entry(id)
                    .or_default()
                    .record(outcome.map(|value| usage::parse_usage(&value, now)), now);
            }
            state.readings.clone()
        };
        self.save_readings(&readings);
        true
    }

    /// The age of account `id`'s reading.
    pub fn reading_age_ms(&self, id: &str, now: u64) -> Option<u64> {
        self.lock().readings.get(id).and_then(|r| r.age_ms(now))
    }
}

pub fn runs_as_root() -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// A home folder in a temporary directory with the given overrides.
    pub struct Home {
        pub dir: PathBuf,
        pub paths: ClaudePaths,
    }

    impl Home {
        pub fn new(name: &str) -> Self {
            Self::with_usage_url(name, "http://127.0.0.1:9")
        }

        /// A home whose usage endpoint is `url` (a test's own server).
        pub fn with_usage_url(name: &str, url: &str) -> Self {
            Self::with_urls(name, url, "http://127.0.0.1:9")
        }

        /// A home whose usage and token endpoints are a test's own servers
        /// (port 9 on loopback: nothing listens).
        pub fn with_urls(name: &str, url: &str, oauth_url: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "tmux-acct-{name}-{}",
                uuid::Uuid::new_v4().simple()
            ));
            std::fs::create_dir_all(dir.join("home/.claude")).unwrap();
            let home = dir.join("home");
            let vars: HashMap<&str, String> = HashMap::from([
                ("HOME", home.to_string_lossy().into_owned()),
                (
                    "XDG_CACHE_HOME",
                    dir.join("cache").to_string_lossy().into_owned(),
                ),
                (
                    "III_CLAUDE_ACCOUNTS_DIR",
                    dir.join("accounts").to_string_lossy().into_owned(),
                ),
                ("III_CLAUDE_USAGE_URL", url.to_string()),
                ("III_CLAUDE_OAUTH_URL", oauth_url.to_string()),
            ]);
            let paths = ClaudePaths::from_vars(|key| vars.get(key).cloned(), false).unwrap();
            Self { dir, paths }
        }

        /// Accounts on this home; sign-ins and profiles are loaded once.
        pub fn accounts(&self) -> Arc<Accounts> {
            let accounts = Arc::new(Accounts::new(
                Some(self.paths.clone()),
                Box::new(credentials::FileStore),
                false,
            ));
            accounts.load_blocking();
            accounts
        }

        pub fn sign_in(&self, dir: &Path, token: &str, expires_at_ms: u64) {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(
                dir.join(".credentials.json"),
                serde_json::json!({"claudeAiOauth": {"accessToken": token, "expiresAt": expires_at_ms,
                    "subscriptionType": "team", "rateLimitTier": "default_claude_team"}})
                .to_string(),
            )
            .unwrap();
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::Home;
    use super::*;

    #[test]
    fn without_a_registry_there_is_the_default_account() {
        let home = Home::new("plain");
        home.sign_in(&home.paths.claude_home, "demo-work", now_ms() + 3_600_000);
        std::fs::write(
            &home.paths.default_json,
            r#"{"oauthAccount":{"emailAddress":"you@company.com","organizationName":"Company","organizationType":"claude_team"},
               "cachedUsageUtilization":{"fetchedAtMs":1000,"utilization":{"seven_day":{"utilization":91,"resets_at":"2999-01-01T00:00:00Z"}}}}"#,
        )
        .unwrap();
        let accounts = home.accounts();
        let snapshot = accounts.snapshot(&PaneCounts {
            per_account: HashMap::from([("default".into(), 2)]),
            following: 2,
            ..PaneCounts::default()
        });
        assert!(accounts.can_fetch());
        assert_eq!(accounts.usage_origin(), Some("http://127.0.0.1:9"));
        let claude = snapshot.claude;
        assert!(!claude.managed);
        assert!(claude.available);
        assert_eq!(claude.global, "default");
        assert_eq!(claude.accounts.len(), 1);
        let work = &claude.accounts[0];
        assert!(work.is_default && work.signed_in && !work.token_expired);
        assert_eq!(work.dir_display, "~/.claude");
        assert_eq!(work.email.as_deref(), Some("you@company.com"));
        assert_eq!(work.plan.as_deref(), Some("team"));
        assert_eq!(work.panes, 2);
        let usage = work.usage.as_ref().unwrap();
        assert_eq!(usage.week.as_ref().unwrap().used_percent, 91.0);
        assert_eq!(usage.as_of_ms, 1000, "Claude Code's own reading");
        assert!(usage.error.is_none());
        let json = serde_json::to_string(&work).unwrap();
        assert!(!json.contains("demo-work"), "no token in the feed");
    }

    #[test]
    fn registered_folders_are_their_accounts() {
        let home = Home::new("dirs");
        let accounts = home.accounts();
        accounts
            .update_registry(|registry| {
                registry.accounts.push(registry::Entry {
                    id: "personal".into(),
                    name: "Personal".into(),
                    color: "green".into(),
                    shared: vec![],
                    created_at_ms: 1,
                });
                Ok(())
            })
            .unwrap();
        accounts.load_blocking();
        let registry = accounts.registry();
        let personal = home.paths.account_dir("personal");
        assert_eq!(
            accounts.account_of_dir(&registry, &personal).as_deref(),
            Some("personal")
        );
        assert_eq!(
            accounts
                .account_of_dir(&registry, &home.paths.claude_home)
                .as_deref(),
            Some("default")
        );
        assert_eq!(
            accounts.account_of_dir(&registry, Path::new("/elsewhere")),
            None
        );
        assert_eq!(
            accounts.env_dir("default").as_deref(),
            Some(home.paths.account_dir("default").to_string_lossy().as_ref()),
            "every account has a folder (G2)"
        );
        assert_eq!(
            accounts.env_dir("personal").as_deref(),
            Some(personal.to_string_lossy().as_ref())
        );
        let (_, views) = accounts.views();
        assert_eq!(views.len(), 2);
        assert!(!views[1].signed_in);
    }

    #[tokio::test]
    async fn expired_or_missing_sign_ins_are_never_sent() {
        let home = Home::new("expired");
        home.sign_in(&home.paths.claude_home, "demo-work", 1_000);
        let accounts = home.accounts();
        assert!(!accounts.refresh(None, true).await, "nothing was asked");
        let snapshot = accounts.snapshot(&PaneCounts::default());
        let work = &snapshot.claude.accounts[0];
        assert!(work.signed_in && work.token_expired);
    }

    #[test]
    fn a_new_token_lifts_a_refusal() {
        let home = Home::new("rejected");
        home.sign_in(&home.paths.claude_home, "demo-old", now_ms() + 3_600_000);
        let accounts = home.accounts();
        accounts
            .lock()
            .readings
            .entry("default".into())
            .or_default()
            .record(Err(usage::FetchError::Unauthorized), now_ms());
        assert!(
            accounts.views().1[0].token_expired,
            "refused: counts as expired"
        );
        // Same token read again (a Keychain looks the same on disk): still refused.
        accounts.reread_credentials("default");
        accounts.load_blocking();
        assert!(accounts.views().1[0].token_expired);
        // Signed in again: a new token, asked again.
        home.sign_in(&home.paths.claude_home, "demo-new", now_ms() + 3_600_000);
        accounts.reread_credentials("default");
        accounts.load_blocking();
        assert!(!accounts.views().1[0].token_expired);
    }

    #[test]
    fn nobody_watching_reads_only_when_another_account_could_take_over() {
        let home = Home::new("unwatched");
        home.sign_in(&home.paths.claude_home, "demo-work", now_ms() + 3_600_000);
        let accounts = home.accounts();
        assert!(!accounts.may_read_unwatched(), "no accounts.json");
        let id = accounts.add("Personal", "green", Some(vec![])).unwrap();
        accounts.load_blocking();
        assert!(
            !accounts.may_read_unwatched(),
            "the other one is signed out"
        );
        home.sign_in(
            &home.paths.account_dir(&id),
            "demo-personal",
            now_ms() + 3_600_000,
        );
        accounts.load_blocking();
        assert!(accounts.may_read_unwatched());
        // The global one alone signed in: nobody could take over.
        std::fs::remove_file(home.paths.claude_home.join(".credentials.json")).unwrap();
        accounts
            .update_registry(|registry| {
                registry.global = id.clone();
                Ok(())
            })
            .unwrap();
        accounts.load_blocking();
        assert!(!accounts.may_read_unwatched());
    }

    /// A sign-in store that counts how often it is asked (a Keychain).
    struct CountingStore(Arc<AtomicU64>);

    impl SecretStore for CountingStore {
        fn read_raw(
            &self,
            dir: &Path,
            env_dir: Option<&str>,
        ) -> Result<Option<credentials::Raw>, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            credentials::FileStore.read_raw(dir, env_dir)
        }

        fn write_raw(
            &self,
            dir: &Path,
            env_dir: Option<&str>,
            value: &credentials::Raw,
        ) -> Result<(), String> {
            credentials::FileStore.write_raw(dir, env_dir, value)
        }
    }

    #[tokio::test]
    async fn nobody_watching_without_accounts_json_reads_no_sign_in() {
        let home = Home::new("gate");
        home.sign_in(&home.paths.claude_home, "demo-work", now_ms() + 3_600_000);
        let asked = Arc::new(AtomicU64::new(0));
        let accounts = Arc::new(Accounts::new(
            Some(home.paths.clone()),
            Box::new(CountingStore(asked.clone())),
            true,
        ));
        assert!(!accounts.may_load(now_ms()));
        accounts.load_soon().await;
        assert_eq!(
            asked.load(Ordering::SeqCst),
            0,
            "no Keychain while nobody watches"
        );
        assert!(!accounts.snapshot(&PaneCounts::default()).claude.accounts[0].signed_in);
        accounts.mark_watched();
        accounts.load_soon().await;
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert!(accounts.snapshot(&PaneCounts::default()).claude.accounts[0].signed_in);
    }

    #[tokio::test]
    async fn an_account_moved_to_stays_signed_in_until_read_again() {
        let home = Home::new("reread");
        home.sign_in(&home.paths.claude_home, "demo-work", now_ms() + 3_600_000);
        let asked = Arc::new(AtomicU64::new(0));
        let accounts = Arc::new(Accounts::new(
            Some(home.paths.clone()),
            Box::new(CountingStore(asked.clone())),
            true,
        ));
        accounts.load_accounts_now(vec![DEFAULT.into()]).await;
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        // A pane just moved there: the next pane of the same switch still
        // finds it signed in.
        accounts.reread_credentials(DEFAULT);
        assert!(accounts.is_signed_in(DEFAULT));
        std::thread::sleep(std::time::Duration::from_millis(2));
        // Read again on the next load, though nothing changed on disk and
        // the Keychain's last read is recent.
        accounts.load_accounts_now(vec![DEFAULT.into()]).await;
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        assert!(accounts.is_signed_in(DEFAULT));
        accounts.load_accounts_now(vec![DEFAULT.into()]).await;
        assert_eq!(asked.load(Ordering::SeqCst), 2, "once");
    }

    #[tokio::test]
    async fn an_explicit_move_reads_its_target_alone() {
        let home = Home::new("target");
        home.sign_in(&home.paths.claude_home, "demo-work", now_ms() + 3_600_000);
        let asked = Arc::new(AtomicU64::new(0));
        let accounts = Arc::new(Accounts::new(
            Some(home.paths.clone()),
            Box::new(CountingStore(asked.clone())),
            true,
        ));
        let id = accounts.add("Personal", "green", Some(vec![])).unwrap();
        home.sign_in(
            &home.paths.account_dir(&id),
            "demo-personal",
            now_ms() + 3_600_000,
        );
        accounts.load_accounts_now(vec![id.clone()]).await;
        assert_eq!(
            asked.load(Ordering::SeqCst),
            1,
            "one Keychain read, the target's"
        );
        assert!(accounts.is_signed_in(&id));
        assert!(!accounts.is_signed_in(DEFAULT), "the others are not read");
        assert_eq!(accounts.lock().loaded_at_ms, 0, "no full load");
        assert!(accounts.lock().codex.is_none(), "no Codex");
    }

    #[test]
    fn the_snapshot_reads_nothing_itself() {
        let home = Home::new("cached");
        let accounts = home.accounts();
        assert!(!accounts.snapshot(&PaneCounts::default()).claude.accounts[0].signed_in);
        home.sign_in(&home.paths.claude_home, "demo-work", now_ms() + 3_600_000);
        assert!(
            !accounts.snapshot(&PaneCounts::default()).claude.accounts[0].signed_in,
            "not loaded yet"
        );
        accounts.load_blocking();
        assert!(accounts.snapshot(&PaneCounts::default()).claude.accounts[0].signed_in);
    }

    #[test]
    fn a_sandbox_never_reads_this_computer_nor_asks_the_endpoint() {
        let dir =
            std::env::temp_dir().join(format!("tmux-sandbox-{}", uuid::Uuid::new_v4().simple()));
        let accounts = Accounts::sandbox(&dir);
        let paths = accounts.paths().unwrap();
        for path in [
            &paths.home,
            &paths.claude_home,
            &paths.root,
            &paths.codex_home,
        ] {
            assert!(path.starts_with(&dir), "{}", path.display());
        }
        assert!(paths.default_json.starts_with(&dir));
        assert!(!accounts.can_fetch());
        // The worker's own unit tests get a sandbox from `from_env` too.
        let from_env = Accounts::from_env();
        assert!(!from_env.can_fetch());
        assert!(
            from_env
                .paths()
                .unwrap()
                .home
                .starts_with(std::env::temp_dir())
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_late_refusal_of_an_old_token_leaves_the_new_one_alone() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let home = Arc::new(Home::with_usage_url("late-401", &url));
        home.sign_in(&home.paths.claude_home, "demo-old", now_ms() + 3_600_000);
        let accounts = home.accounts();
        let (server_home, server_accounts) = (home.clone(), accounts.clone());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
            }
            // Signed in again while the old token was being asked about.
            server_home.sign_in(
                &server_home.paths.claude_home,
                "demo-new-token",
                now_ms() + 3_600_000,
            );
            tokio::task::spawn_blocking(move || server_accounts.load_blocking())
                .await
                .unwrap();
            socket
                .write_all(
                    b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                )
                .await
                .unwrap();
        });
        accounts.refresh(None, false).await;
        server.await.unwrap();
        assert!(
            !accounts.views().1[0].token_expired,
            "the 401 was about the old token"
        );
    }

    #[tokio::test]
    async fn a_failed_reading_is_cached_without_the_token() {
        let home = Home::new("cache");
        home.sign_in(
            &home.paths.claude_home,
            "demo-secret-token",
            now_ms() + 3_600_000,
        );
        let accounts = home.accounts();
        // Port 9 on loopback: nothing listens, so it fails as `network`.
        assert!(accounts.refresh(None, false).await);
        assert!(!accounts.refresh(None, false).await, "not due again yet");
        let cache = std::fs::read_to_string(home.paths.cache_file.as_ref().unwrap()).unwrap();
        assert!(cache.contains("network"));
        assert!(!cache.contains("demo-secret-token"));
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(home.paths.cache_file.as_ref().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}
