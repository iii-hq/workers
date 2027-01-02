//! The agents the worker runs: the configuration as loaded, each agent's
//! cached probe, the probes themselves, and the per-agent functions.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio::task::JoinHandle;

use crate::agent_path::{PathSources, build, read_shell_path, usable_folders};
use crate::builtin::{
    Builtin, Found, declared_files, detect, iii_cli_env, merge, missing_adapter, shares_name,
};
use crate::cache::{AgentCache, ProbeStatus, SCOPE};
use crate::config::{AgentEntry, AutoAllow, Issue, RawConfig, Settings, parse};
use crate::describe;
use crate::functions::agent_functions;
use crate::gateway::profile::Kind as Profile;
use crate::host::{Host, state_get, state_set};
use crate::options::{Records, follows_new_chats};
use crate::probe::{ProbeTimings, probe};
use crate::process::find_on_agent_path;
use crate::reconcile::Registry;
use crate::route::Route;
use crate::runtime::{RunTimings, Runs};
use crate::sign_in::{SignInTimings, SignIns};

/// How long an apply waits for the built-ins' detection, which stats files
/// and can hang on a stale network mount.
const DETECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How often the recheck runs, unless `ManagerOptions.recheck_every` says otherwise.
pub const RECHECK_EVERY: Duration = Duration::from_secs(300);

pub(crate) const STOPPING: &str = "acp-client is stopping.";

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AgentRow {
    /// The key of the agent's entry.
    pub agent: String,
    /// `acp-<agent>`.
    pub harness: String,
    pub name: String,
    /// The command the agent starts with; for a built-in, with its arguments.
    pub command: String,
    /// `ready`, `sign_in`, `install`, `soon` or `disabled`.
    pub state: String,
    pub detail: Option<String>,
    /// The agent's own name and version, from its last probe.
    pub agent_name: Option<String>,
    pub agent_version: Option<String>,
    pub live_sessions: usize,
    /// Made from a row of the table of known agent CLIs, not written by the person.
    pub builtin: bool,
    /// Signed out, and its last `initialize` listed a method the app can run.
    pub can_sign_in: bool,
    /// Ready, and the agent can sign out over ACP.
    pub can_sign_out: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AgentsList {
    pub agents: Vec<AgentRow>,
    /// The entries that were skipped, and settings that fell back to a default.
    pub issues: Vec<Issue>,
    /// Agents found on this computer that stay off, as nobody has checked that
    /// they ask before they act. `"agents": {"<agent>": {"disabled": false}}` in
    /// the settings turns one on.
    pub off: Vec<OffRow>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OffRow {
    pub agent: String,
    pub name: String,
    /// What it would start with.
    pub command: String,
}

#[derive(Default)]
pub struct ManagerOptions {
    pub probe: ProbeTimings,
    pub run: RunTimings,
    /// The engine the worker connected to, given to agents as `III_URL`.
    /// `None` keeps agents from being told about the iii command line tool.
    pub engine_url: Option<String>,
    /// Where the agent PATH comes from. The default runs no shell and adds
    /// no folder, so a test never runs the person's shell.
    pub paths: PathSources,
    /// The known agent CLIs looked for on the agent PATH. The default looks
    /// for none, so a test never starts a CLI installed on the machine.
    pub builtins: &'static [Builtin],
    /// How often the timer of `start_rechecks` runs a recheck; `None` is
    /// [`RECHECK_EVERY`].
    pub recheck_every: Option<Duration>,
    /// How long an apply waits for the built-ins' detection; `None` is 5 s.
    pub detect_timeout: Option<Duration>,
    /// The cache folder the files of a person's message are written under
    /// for the agent (`iii/acp/uploads`); `None` is the worker's user's.
    pub uploads_cache: Option<PathBuf>,
    /// Parent of the fx gateway profiles. Tests give each worker its own.
    pub fx_profiles: Option<PathBuf>,
    /// Parent of Goose's gateway profiles.
    pub goose_profiles: Option<PathBuf>,
    pub sign_in: SignInTimings,
    /// Where Codex keeps the person's own command rules (`rules.rs`). The
    /// default names no folder, so a test never reads the person's.
    pub codex: crate::rules::Folders,
    /// Run at the start of each detection, on its blocking thread, so a test
    /// can hold a detection the way a dead mount would.
    #[cfg(feature = "test-fixtures")]
    pub detect_hook: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// A built-in's files as a detection saw them: the one it runs, or needs, and
/// its app server's.
type FileStamps = [crate::builtin::FileStamp; 2];

struct Inner {
    settings: Settings,
    /// Only for enabled entries, and always for the entry's fingerprint.
    caches: HashMap<String, AgentCache>,
    // Only what a separate gateway process actually listed, never the person's defaults.
    profile_models: HashMap<String, Vec<crate::gateway::Model>>,
    shell: ShellRead,
    /// The file of each row the latest detection that returned found, by
    /// key: the one a recheck watches (`codex` for Codex through `npx`).
    found_files: HashMap<String, FileStamps>,
    /// For a built-in whose last probe failed: its file as the detection
    /// before that probe saw it. A recheck probes it again only once its
    /// file changed, so a program that only shares a row's name is not
    /// started on every recheck.
    failed_files: HashMap<String, FileStamps>,
    /// How many whole results each agent's cache took: a probe's, or what a
    /// turn's `initialize` and `session/new` found. A probe started before
    /// the latest one is older than it.
    outcomes: HashMap<String, u64>,
}

/// The login shell's PATH and its one read at a time.
#[derive(Default)]
struct ShellRead {
    /// The last PATH a read got; a failed read keeps it.
    path: Option<String>,
    running: bool,
    /// A read was started since boot or since `login_shell_path` was last off.
    started: bool,
    /// The last read failed and that was logged at `warn`.
    warned: bool,
}

/// What a detection of built-ins gives: the rows found and the files the
/// raw entries' commands run.
type Detection = (Vec<Found>, Vec<PathBuf>);

/// Only touched while `applying` is held.
#[derive(Default)]
struct Applying {
    /// The last entry read from the engine and applied: a re-apply applies it again.
    stored: Option<RawConfig>,
    /// The last detection, kept while it has not returned: `spawn_blocking`
    /// cannot be cancelled, and one stuck on a dead mount must not pile up.
    detection: Option<JoinHandle<Detection>>,
    /// A detection was missed since the last that returned, and that was logged at `warn`.
    missed: bool,
}

pub struct Manager {
    host: Arc<dyn Host>,
    pub(crate) options: ManagerOptions,
    registry: Registry,
    /// The conversations, by iii session id.
    pub(crate) runs: Runs,
    /// Never held across an await, so describe never waits on the engine.
    inner: Mutex<Inner>,
    applying: tokio::sync::Mutex<Applying>,
    /// Held from a cache change to its `state::set`, so state ends with the last one.
    writes: tokio::sync::Mutex<()>,
    /// One probe at a time per agent.
    probes: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// One preview at a time per agent.
    previews: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// One recheck at a time.
    rechecking: tokio::sync::Mutex<()>,
    /// The task of `start_rechecks`.
    rechecks: Mutex<Option<JoinHandle<()>>>,
    /// Set first by `shutdown`: no apply, probe or timer runs after it.
    closing: AtomicBool,
    pub(crate) sign_ins: SignIns,
    /// The options each chat picked.
    pub(crate) records: Records,
    /// The order of each conversation's `account_in_use` writes.
    pub(crate) in_use: crate::account::InUseOrders,
    pub(crate) names: crate::names::Names,
    offers: crate::gateway::Offers,
    /// The agents whose last start had to do without the gateway's models.
    without_models: Mutex<HashSet<String>>,
}

impl Manager {
    pub fn new(host: Arc<dyn Host>, options: ManagerOptions) -> Arc<Manager> {
        Arc::new(Manager {
            host,
            options,
            registry: Registry::default(),
            runs: Runs::default(),
            inner: Mutex::new(Inner {
                settings: parse(&RawConfig(Map::new())),
                caches: HashMap::new(),
                profile_models: HashMap::new(),
                shell: ShellRead::default(),
                found_files: HashMap::new(),
                failed_files: HashMap::new(),
                outcomes: HashMap::new(),
            }),
            applying: tokio::sync::Mutex::default(),
            writes: tokio::sync::Mutex::new(()),
            probes: Mutex::new(HashMap::new()),
            previews: Mutex::new(HashMap::new()),
            rechecking: tokio::sync::Mutex::new(()),
            rechecks: Mutex::new(None),
            closing: AtomicBool::new(false),
            sign_ins: SignIns::default(),
            records: Records::default(),
            in_use: crate::account::InUseOrders::default(),
            names: crate::names::Names::default(),
            offers: Default::default(),
            without_models: Default::default(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Diffs the agents, loads and probes the added or changed ones, and
    /// registers the functions of every enabled agent. A boot is the add of
    /// every agent, so it probes them all.
    pub async fn apply_config(self: &Arc<Self>, raw: RawConfig) {
        let mut applying = self.applying.lock().await;
        self.apply(&mut applying, raw, true).await;
    }

    /// Applies the stored entry again, so built-ins follow the agent PATH,
    /// and gives the keys whose probe it started. Does nothing before an
    /// entry was read.
    ///
    /// Boxed: an apply can start a shell read, which re-applies, and the
    /// compiler cannot size a future that contains itself.
    pub(crate) fn reapply(
        self: &Arc<Self>,
    ) -> Pin<Box<dyn Future<Output = Vec<String>> + Send + '_>> {
        Box::pin(async move {
            let mut applying = self.applying.lock().await;
            let Some(raw) = applying.stored.clone() else {
                return vec![];
            };
            self.apply(&mut applying, raw, false).await
        })
    }

    /// `from_engine`: `raw` was just read from the engine. A re-apply keeps
    /// the stricter `auto_allow` of now and `raw`: a failed reload turned it
    /// off, and the stored entry says nothing about that failure. Gives the keys
    /// whose probe it started.
    async fn apply(
        self: &Arc<Self>,
        applying: &mut Applying,
        raw: RawConfig,
        from_engine: bool,
    ) -> Vec<String> {
        // Else a shell read or recheck that ends after `shutdown` registers
        // the agents again and starts their probes.
        if self.is_closing() {
            return vec![];
        }
        let mut new = parse(&raw);
        let detection = self.detect_builtins(applying, &raw, &new).await;
        // A detection can outlast the start of `shutdown`.
        if self.is_closing() {
            return vec![];
        }
        let old = self.lock().settings.clone();
        let missed = detection.is_none();
        let (found, declared) = detection.unwrap_or_default();
        if !missed {
            self.lock().found_files = found
                .iter()
                .map(|f| {
                    let app_server = f.app_server.clone().unwrap_or_default();
                    let files = [(f.canonical.clone(), f.stamp), app_server];
                    (f.key.to_string(), files)
                })
                .collect();
        }
        // A CLI missing for a moment (mid reinstall) must not end a turn.
        let keep = |e: &AgentEntry| missed || self.runs.live_sessions(&e.key) > 0;
        merge(
            &mut new,
            &raw,
            self.options.builtins,
            &found,
            &declared,
            &old,
            &keep,
        );
        if !missed {
            crate::builtin::tell_missing(&mut new, &raw);
        }
        if !new.protocol_v2 {
            new.agents.values_mut().for_each(|e| e.protocol = 1);
        }
        if from_engine {
            applying.stored = Some(raw);
        } else {
            new.auto_allow = new.auto_allow.min(old.auto_allow);
        }
        // Else an entry that fails a check just never shows in the Chat.
        if logs_issues(from_engine, &new.issues, &old.issues) {
            for i in &new.issues {
                tracing::warn!(path = %i.path, "{}", i.message);
            }
        }
        let enabled = |s: &Settings, key: &str| s.agents.get(key).filter(|e| !e.disabled).cloned();
        let (fresh, gone, shell, level_changed, rerouted, moved) = {
            let mut inner = self.lock();
            let old = &inner.settings;
            // Removed, disabled or now invalid, with the text its running
            // turns end with.
            let gone: Vec<(String, String)> = old
                .agents
                .values()
                .filter(|e| !e.disabled && enabled(&new, &e.key).is_none())
                .map(|e| (e.key.clone(), gone_reason(e, &new)))
                .collect();
            let fresh: Vec<AgentEntry> = new
                .agents
                .values()
                .filter(|e| !e.disabled)
                // A built-in and an entry of the person's can run the same
                // launch (the bare `codex-acp`): neither keeps the other's state.
                .filter(|e| {
                    enabled(old, &e.key).is_none_or(|o| {
                        o.fingerprint() != e.fingerprint() || o.builtin != e.builtin
                    })
                })
                .cloned()
                .collect();
            for key in gone
                .iter()
                .map(|(k, _)| k)
                .chain(fresh.iter().map(|e| &e.key))
            {
                inner.caches.remove(key);
                inner.profile_models.remove(key);
            }
            let level_changed = inner.settings.auto_allow != new.auto_allow;
            // Another program answers for these now. What the last one told
            // stands until the probe ends.
            let moved = inner.settings.gateway != new.gateway;
            if moved {
                inner.profile_models.clear();
            }
            let switched = |entry: &AgentEntry| {
                let direct = crate::builtin::app_server(self.options.builtins, entry);
                // Its list of models is another one.
                let takes = Profile::of(entry).is_some()
                    || crate::habits::Habits::opencode_acp(entry)
                    || crate::habits::Habits::kilo_acp(entry)
                    || matches!(direct, Some(crate::route::Direct::Pi(_)));
                moved && takes
                    || direct.is_some_and(|direct| {
                        direct.enabled(&inner.settings) != direct.enabled(&new)
                    })
            };
            let rerouted: Vec<String> = (new.agents.values())
                .filter(|e| !e.disabled && switched(e))
                .filter(|e| fresh.iter().all(|f| f.key != e.key))
                .map(|e| e.key.clone())
                .collect();
            inner.settings = new;
            let Inner {
                settings,
                failed_files,
                ..
            } = &mut *inner;
            failed_files.retain(|key, _| enabled(settings, key).is_some_and(|e| e.builtin));
            let shell = self.claim_shell_read(&mut inner);
            (fresh, gone, shell, level_changed, rerouted, moved)
        };
        if moved {
            self.offers.moved(|| self.gateway());
        }
        if level_changed {
            self.tell_level();
        }
        for (key, _) in &gone {
            self.end_sign_ins(key, None);
        }
        for entry in &fresh {
            self.end_sign_ins(&entry.key, Some(&entry.fingerprint()));
        }
        // In the background: a login shell runs the person's startup files.
        if let Some(shell) = shell {
            let manager = self.clone();
            tokio::spawn(async move { manager.read_shell(shell).await });
        }
        let mut probed: Vec<String> = fresh.iter().map(|e| e.key.clone()).collect();
        for key in rerouted {
            probed.push(key.clone());
            let manager = self.clone();
            tokio::spawn(async move { manager.run_probe(&key, true).await });
        }
        for entry in fresh {
            self.load_cache(&entry).await;
            let manager = self.clone();
            tokio::spawn(async move {
                let hidden = manager.is_hidden(&entry);
                manager.run_probe(&entry.key, false).await;
                manager.show_answered(&entry, hidden).await;
            });
        }
        let entries: Vec<_> = {
            let inner = self.lock();
            let agents = inner.settings.agents.values();
            agents
                .filter(|e| !e.disabled && !self.hides(&inner, e))
                .cloned()
                .collect()
        };
        let wanted = entries
            .iter()
            .flat_map(|e| agent_functions(self, e))
            .collect();
        // The cache reads above are engine calls: shutdown may have started meanwhile.
        if self.is_closing() {
            return vec![];
        }
        self.registry.apply(self.host.as_ref(), wanted).await;
        for (key, why) in gone {
            self.stop_agent(&key, why).await;
        }
        probed
    }

    /// The built-ins found on the agent PATH `new.login_shell_path` gives.
    /// `None` when the detection timed out, failed, or could not start
    /// because the last one has not returned: then no built-in is added and
    /// none removed for being missing.
    async fn detect_builtins(
        &self,
        applying: &mut Applying,
        raw: &RawConfig,
        new: &Settings,
    ) -> Option<Detection> {
        let table = self.options.builtins;
        // With `auto_detect` off `merge` adds nothing: no folder is searched.
        if table.is_empty() || !new.auto_detect {
            return Some(Detection::default());
        }
        let missed = |applying: &mut Applying, why: &str| {
            if std::mem::replace(&mut applying.missed, true) {
                tracing::debug!(%why, "no detection of installed agent CLIs this time");
            } else {
                tracing::warn!(%why, "no detection of installed agent CLIs this time; the built-in agents stay as they were");
            }
            None
        };
        if applying
            .detection
            .as_ref()
            .is_some_and(|d| !d.is_finished())
        {
            return missed(applying, "the last detection has not returned");
        }
        let path = self.agent_path_with(new.login_shell_path);
        let raw = raw.clone();
        #[cfg(feature = "test-fixtures")]
        let hook = self.options.detect_hook.clone();
        let detection = applying
            .detection
            .insert(tokio::task::spawn_blocking(move || {
                #[cfg(feature = "test-fixtures")]
                if let Some(hook) = hook {
                    hook();
                }
                let path = path.as_deref();
                (detect(table, path), declared_files(&raw, path))
            }));
        let timeout = self.options.detect_timeout.unwrap_or(DETECT_TIMEOUT);
        match tokio::time::timeout(timeout, detection).await {
            Err(_) => missed(applying, "it timed out"),
            Ok(joined) => {
                applying.detection = None;
                match joined {
                    Ok(detection) => {
                        applying.missed = false;
                        Some(detection)
                    }
                    Err(error) => missed(applying, &error.to_string()),
                }
            }
        }
    }

    /// The shell to read now, if any: only when `login_shell_path` is on and
    /// no read was started since boot or since it was last seen off, so rc
    /// files that start a program (`eval $(ssh-agent)`) run once, not on
    /// every apply.
    fn claim_shell_read(&self, inner: &mut Inner) -> Option<PathBuf> {
        let state = &mut inner.shell;
        if !inner.settings.login_shell_path {
            state.started = false;
            return None;
        }
        if state.started || state.running {
            return None;
        }
        state.started = true;
        let Some(shell) = self.options.paths.shell.clone() else {
            tracing::debug!("no login shell found, so the agent PATH has nothing from one");
            return None;
        };
        state.running = true;
        Some(shell)
    }

    /// One read, and one more with the longer bound when it timed out. A
    /// failure keeps the last PATH read.
    async fn read_shell(self: &Arc<Self>, shell: PathBuf) {
        let paths = &self.options.paths;
        let mut read = read_shell_path(&shell, paths.shell_timeout).await;
        if read.as_ref().is_err_and(|why| why.starts_with("timed out")) {
            read = read_shell_path(&shell, paths.shell_retry_timeout).await;
        }
        let mut inner = self.lock();
        let state = &mut inner.shell;
        state.running = false;
        let shell = shell.display();
        match read {
            Ok(path) => {
                tracing::debug!(%shell, %path, "read PATH from the login shell");
                let changed = state.path.as_ref() != Some(&path);
                state.path = Some(path);
                state.warned = false;
                drop(inner);
                // A CLI only on the shell PATH shows now, not at the next recheck.
                if changed {
                    let manager = self.clone();
                    tokio::spawn(async move { manager.reapply().await });
                }
            }
            Err(reason) if !state.warned => {
                state.warned = true;
                tracing::warn!(%shell, %reason, "could not read PATH from the login shell; agents get the worker's PATH and the usual install folders");
            }
            Err(reason) => {
                tracing::debug!(%shell, %reason, "could not read PATH from the login shell")
            }
        }
    }

    /// The stored probe of `entry`, kept when it was for the same launch.
    async fn load_cache(&self, entry: &AgentEntry) {
        let stored = match state_get(self.host.as_ref(), SCOPE, &entry.key).await {
            Ok(stored) => stored,
            Err(error) => {
                tracing::warn!(agent = %entry.key, %error, "could not read the cached probe");
                None
            }
        };
        let Some(stored) = stored else { return };
        match serde_json::from_value::<AgentCache>(stored) {
            Ok(mut cache) if cache.fingerprint == entry.fingerprint() => {
                cache.drop_thinking_level_modes();
                // The runtime may have filled it meanwhile, and that is newer.
                self.lock().caches.entry(entry.key.clone()).or_insert(cache);
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(agent = %entry.key, %error, "ignoring an unreadable cached probe")
            }
        }
    }

    /// Whether `entry` is a built-in that may be another program under its
    /// command's name, as it has not answered as an agent yet: it is not
    /// listed and is no harness.
    fn hides(&self, inner: &Inner, entry: &AgentEntry) -> bool {
        let answered = inner.caches.get(&entry.key).is_some_and(|c| c.answered);
        shares_name(self.options.builtins, entry) && !answered
    }

    fn is_hidden(&self, entry: &AgentEntry) -> bool {
        self.hides(&self.lock(), entry)
    }

    /// Registers the functions of `entry`, `hidden` before its probe, once
    /// that found an agent.
    async fn show_answered(self: &Arc<Self>, entry: &AgentEntry, hidden: bool) {
        if hidden && !self.is_hidden(entry) {
            self.reapply().await;
        }
    }

    /// The lock that keeps the probes of `key` one at a time.
    pub(crate) fn probe_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut probes = self.probes.lock().unwrap_or_else(|e| e.into_inner());
        probes.entry(key.to_string()).or_default().clone()
    }

    /// The lock that keeps the previews of `key` one at a time.
    pub(crate) fn preview_lock(&self, key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut previews = self.previews.lock().unwrap_or_else(|e| e.into_inner());
        previews.entry(key.to_string()).or_default().clone()
    }

    async fn run_probe(&self, key: &str, asked: bool) -> bool {
        let one = self.probe_lock(key);
        let _one = one.lock().await;
        self.probe_held(key, asked).await
    }

    /// The probe of `key`; the caller holds its probe lock. `asked`: a person
    /// asked for it, so its result is stored even when a turn stored a newer
    /// one. True when it found the agent ready, stored or not.
    async fn probe_held(&self, key: &str, asked: bool) -> bool {
        if self.is_closing() {
            return false;
        }
        let Some(entry) = self.entry(key).await else {
            return false;
        };
        let (file, before) = {
            let inner = self.lock();
            let file = inner.found_files.get(key).cloned();
            (file, inner.outcomes.get(key).copied())
        };
        let (engine_url, agent_path) = (self.iii_url(), self.agent_path_for(&entry));
        let route = self.route(&entry);
        let mut env = entry.env.clone();
        let handed = self
            .give_gateway(&entry, route, agent_path.as_deref(), &mut env, true)
            .await;
        let mut cache = probe(
            &entry,
            &env,
            route,
            engine_url.as_deref(),
            iii_cli_env(self.options.builtins, &entry),
            agent_path.as_deref(),
            &self.options.probe,
        )
        .await;
        if let Some(handed) = &handed {
            handed.tell_windows(&mut cache);
        }
        let gateway = self.gateway();
        let mut profile_models = Vec::new();
        if let Some(kind) = Profile::of(&entry)
            // A Goose without a default provider can initialize but cannot
            // open an ordinary session. Its gateway has its own provider.
            && (matches!(cache.status, ProbeStatus::Ready | ProbeStatus::SignIn)
                || kind == Profile::Goose && cache.protocol_version.is_some())
            && let Some(offer) = self.offer(&entry, true).await
        {
            profile_models = offer
                .probe_profile(
                    kind,
                    &entry,
                    self.profile_home(&entry, kind),
                    agent_path.as_deref(),
                    &self.options.probe,
                )
                .await;
        }
        let ready = cache.status == ProbeStatus::Ready;
        let _write = self.writes.lock().await;
        {
            let mut inner = self.lock();
            // The entry changed while it ran: its own probe follows this one.
            let current = inner.settings.agents.get(key).filter(|e| !e.disabled);
            if current.is_none_or(|e| e.fingerprint() != cache.fingerprint) {
                return false;
            }
            if gateway == inner.settings.gateway && Profile::of(&entry).is_some() {
                inner.profile_models.insert(key.to_string(), profile_models);
            }
            // A turn's `initialize` or `session/new` ended while it ran (a
            // turn takes no probe lock): what that turn found is newer than
            // this probe's start. A live session's option or mode update is not.
            if !asked && inner.outcomes.get(key).copied() != before {
                return ready;
            }
            *inner.outcomes.entry(key.to_string()).or_default() += 1;
            // Only an answer to the probe's offer of 2 tells about v2: a probe
            // that got none keeps what an earlier offer learned.
            let answered =
                cache.v2_refused || (entry.protocol == 2 && cache.protocol_version == Some(2));
            if !answered {
                cache.v2_refused = inner
                    .caches
                    .get(key)
                    .filter(|old| old.fingerprint == cache.fingerprint)
                    .is_some_and(|old| old.v2_refused);
            }
            // The agent may list its commands after the probe stopped waiting:
            // the list a restored cache or a live session holds still stands.
            if cache.available_commands.is_none() {
                cache.available_commands = inner
                    .caches
                    .get(key)
                    .filter(|old| old.fingerprint == cache.fingerprint)
                    .and_then(|old| old.available_commands.clone());
            }
            // The probe opened one model: what turns learned of the others stands.
            if let Some(old) = inner.caches.get(key)
                && old.fingerprint == cache.fingerprint
            {
                cache.keep_model_lists(old);
                // Only a turn starts OpenCode's server: a probe goes over ACP
                // and can't tell which way the chats run.
                let own_server = crate::builtin::app_server(self.options.builtins, &entry)
                    .filter(|direct| direct.enabled(&inner.settings))
                    .is_some_and(|d| matches!(d, crate::route::Direct::OpenCode(_)));
                if own_server {
                    cache.direct = old.direct;
                }
            }
            // Not `Install`: a script whose interpreter is gone is that too.
            cache.answered = matches!(cache.status, ProbeStatus::Ready | ProbeStatus::SignIn)
                || (inner.caches.get(key))
                    .is_some_and(|old| old.answered && old.fingerprint == cache.fingerprint);
            inner.caches.insert(key.to_string(), cache.clone());
            match file.filter(|_| entry.builtin && cache.status == ProbeStatus::Failed) {
                Some(file) => inner.failed_files.insert(key.to_string(), file),
                None => inner.failed_files.remove(key),
            };
        }
        self.persist(key, &cache).await;
        ready
    }

    /// The timed pass: the built-ins follow the agent PATH (the stored entry
    /// applied again; the shell is not read), then each agent that is not
    /// ready is probed again, one after another. False at once when a
    /// recheck is already running.
    pub async fn recheck(self: &Arc<Self>) -> bool {
        let Ok(_one) = self.rechecking.try_lock() else {
            return false;
        };
        // The re-apply just started the probe of these: once is enough.
        let probed = self.reapply().await;
        let back = self.models_are_back().await;
        let keys: Vec<String> = self.lock().settings.agents.keys().cloned().collect();
        for key in keys.into_iter().filter(|k| !probed.contains(k)) {
            let lock = self.probe_lock(&key);
            // A probe already running for it tells what this one would.
            let Ok(_probing) = lock.try_lock() else {
                continue;
            };
            if !self.probes_again(&key, back.contains(&key)) {
                continue;
            }
            tracing::debug!(agent = %key, "the recheck probes the agent again");
            let entry = self.entry(&key).await;
            let hidden = entry.as_ref().is_some_and(|e| self.is_hidden(e));
            self.probe_held(&key, false).await;
            if let Some(entry) = entry {
                self.show_answered(&entry, hidden).await;
            }
        }
        true
    }

    /// True for an enabled agent whose last probe did not end ready and that
    /// has no live process or running turn. A `failed` built-in only once its
    /// file changed. No cache: its first probe is still running. `more`: a
    /// ready one would list more models now.
    fn probes_again(&self, key: &str, more: bool) -> bool {
        let inner = self.lock();
        let Some(entry) = inner.settings.agents.get(key).filter(|e| !e.disabled) else {
            return false;
        };
        let Some(cache) = inner.caches.get(key) else {
            return false;
        };
        let unchanged = || {
            let failed = inner.failed_files.get(key);
            failed.is_some_and(|f| inner.found_files.get(key) == Some(f))
        };
        (cache.status != ProbeStatus::Ready || more)
            && self.runs.live_sessions(key) == 0
            && !(entry.builtin && cache.status == ProbeStatus::Failed && unchanged())
    }

    /// Runs a recheck every `recheck_every`, the first one interval from now,
    /// until `shutdown`. A second call, or one after `shutdown`, starts nothing.
    pub fn start_rechecks(self: &Arc<Self>) {
        let mut task = self.rechecks.lock().unwrap_or_else(|e| e.into_inner());
        // Read under the lock `shutdown` takes the task with, after it set
        // `closing`: a timer started before is aborted there, none after.
        if task.is_some() || self.is_closing() {
            return;
        }
        let every = self.options.recheck_every.unwrap_or(RECHECK_EVERY);
        let manager = Arc::downgrade(self);
        *task = Some(tokio::spawn(async move {
            let start = tokio::time::Instant::now() + every;
            let mut ticks = tokio::time::interval_at(start, every);
            // A recheck that outlasts the interval makes the next tick skip.
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                let Some(manager) = manager.upgrade() else {
                    return;
                };
                manager.recheck().await;
            }
        }));
    }

    async fn persist(&self, key: &str, cache: &AgentCache) {
        let value = serde_json::to_value(cache).expect("the cache serializes");
        if let Err(error) = state_set(self.host.as_ref(), SCOPE, key, value).await {
            tracing::warn!(agent = %key, %error, "could not store the cached probe");
        }
    }

    fn unknown(key: &str) -> String {
        format!("No agent `{key}` is configured, or it is disabled.")
    }

    pub(crate) fn snapshot(&self, key: &str) -> Result<(AgentEntry, Option<AgentCache>), String> {
        let inner = self.lock();
        let entry = inner.settings.agents.get(key).filter(|e| !e.disabled);
        let entry = entry.cloned().ok_or_else(|| Self::unknown(key))?;
        Ok((entry, inner.caches.get(key).cloned()))
    }

    /// The version the agent gave when it last ran.
    pub(crate) fn agent_version(&self, key: &str) -> Option<String> {
        let inner = self.lock();
        inner.caches.get(key)?.agent_info.as_ref()?.version.clone()
    }

    /// From the cache alone: never starts a process.
    pub async fn describe(&self, key: &str) -> Result<Value, String> {
        let (entry, cache) = self.snapshot(key)?;
        let mut said = describe::describe(&entry, cache.as_ref());
        if matches!(
            self.app_server_of(&entry),
            Some(crate::route::Direct::OpenCode(_))
        ) && crate::opencode::second(
            cache
                .as_ref()
                .and_then(|c| c.agent_info.as_ref()?.version.as_deref()),
        ) {
            said["capabilities"]["steer"] = json!(true);
        }
        // The gateway can work while the person's usual connection needs
        // sign-in. Keep the latter's state for the sign-in page.
        if let Some(models) = self
            .lock()
            .profile_models
            .get(key)
            .filter(|m| !m.is_empty())
        {
            if said["state"] == "sign_in" || said["state"] == "soon" {
                said["state"] = json!("ready");
                said["detail"] = json!(format!(
                    "Only the gateway is ready. Check {}'s own connection to use its other models.",
                    entry.name
                ));
            }
            said["capabilities"]["model"] = json!(true);
            if models.iter().any(|m| !m.efforts.is_empty()) {
                said["capabilities"]["effort"] = json!(true);
            }
        }
        said["capabilities"]["instructions"] = json!(self.gets_note(&entry));
        if self.route(&entry).is_pi() {
            said["capabilities"]["steer"] = json!(cache.as_ref().is_some_and(|c| c.direct));
        }
        // A command of its that calls iii is asked about (`limits.rs`), unless
        // a rule of the person's lets it past. Read in Codex's own folder: an
        // added account has a link to it, and one with other rules, or a
        // project's, is seen when a turn starts there.
        if !crate::builtin::asks_in(self.options.builtins, &entry).is_empty() {
            let why = self.options.codex.lifted(None, None);
            said["capabilities"]["limits"] = json!(why.is_none());
            if let Some(why) = why {
                said["limits_detail"] = json!(why);
            }
        }
        // Left out where it isn't so: a harness that doesn't know the field
        // ignores it, and one that does takes no answer for a no.
        if follows_new_chats(&entry, cache.as_ref(), self.auto_allow()) {
            said["capabilities"]["mode_follows"] = Value::Bool(true);
        }
        Ok(said)
    }

    /// Whether the agent gets the iii note, which ends with the instructions
    /// of the conversation's client. A relative entry of its PATH has no
    /// folder yet, so it doesn't count.
    fn gets_note(&self, entry: &AgentEntry) -> bool {
        let path = self.agent_path_for(entry);
        self.iii_url().is_some()
            && find_on_agent_path("iii", &entry.env, path.as_deref(), Path::new("/")).is_ok()
    }

    pub async fn models(&self, key: &str) -> Result<Value, String> {
        let (entry, cache) = self.snapshot(key)?;
        let mut list = describe::models(&entry, cache.as_ref());
        if let Some(models) = self.lock().profile_models.get(key) {
            crate::gateway::profile::append(&mut list, &entry, models);
        }
        Ok(list)
    }

    pub async fn commands(&self, key: &str) -> Result<Value, String> {
        let (_, cache) = self.snapshot(key)?;
        Ok(describe::commands(cache.as_ref()))
    }

    pub async fn list(&self) -> AgentsList {
        let inner = self.lock();
        let agents = inner
            .settings
            .agents
            .values()
            .filter(|e| !self.hides(&inner, e))
            .map(|e| row(e, inner.caches.get(&e.key), self.runs.live_sessions(&e.key)))
            .collect();
        let off = self.options.builtins.iter().filter(|row| {
            row.asks == crate::builtin::Asks::Off
                && inner.found_files.contains_key(row.key)
                && !inner.settings.agents.contains_key(row.key)
                // Turned on, but something else is in the way: an issue says what.
                && (inner.settings.issues.iter()).all(|i| i.path != format!("agents.{}", row.key))
        });
        let off = off
            .map(|row| OffRow {
                agent: row.key.to_string(),
                name: row.name.to_string(),
                command: std::iter::once(&row.command)
                    .chain(row.args)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" "),
            })
            .collect();
        AgentsList {
            agents,
            off,
            issues: inner.settings.issues.clone(),
        }
    }

    /// Probes the agent now, after any probe already running for it.
    pub async fn probe(self: &Arc<Self>, key: &str) -> Result<AgentRow, String> {
        let (entry, _) = self.snapshot(key)?;
        let hidden = self.is_hidden(&entry);
        let one = self.probe_lock(key);
        let row = {
            let _one = one.lock().await;
            self.probe_row(key).await
        };
        self.show_answered(&entry, hidden).await;
        row
    }

    /// A probe no person asked for, after any already running for the agent:
    /// what a turn found while it ran stands, as in the timed recheck. True
    /// when this probe itself found the agent ready.
    pub(crate) async fn probe_unasked(&self, key: &str) -> bool {
        self.run_probe(key, false).await
    }

    /// The probe of `key` and its row after it; the caller holds its probe lock.
    pub(crate) async fn probe_row(&self, key: &str) -> Result<AgentRow, String> {
        self.probe_held(key, true).await;
        // The probe did not run: the row would be from before.
        if self.is_closing() {
            return Err(STOPPING.into());
        }
        let (entry, cache) = self.snapshot(key)?;
        Ok(row(&entry, cache.as_ref(), self.runs.live_sessions(key)))
    }

    /// The enabled entry of `key`.
    pub async fn entry(&self, key: &str) -> Option<AgentEntry> {
        self.snapshot(key).ok().map(|(entry, _)| entry)
    }

    pub async fn cache(&self, key: &str) -> Option<AgentCache> {
        self.lock().caches.get(key).cloned()
    }

    /// Applies `f` to the agent's cache, a new one when none is cached, and
    /// stores it. Does nothing for a key with no enabled entry. `since`: the
    /// sign-in count the sending process started under; a process from before
    /// a sign-in or sign-out writes nothing. For a live session's partial
    /// update: a probe running meanwhile still stores its result.
    pub async fn update_cache(
        &self,
        key: &str,
        since: u64,
        f: impl FnOnce(&mut AgentCache) + Send,
    ) {
        self.write_cache(key, since, false, f).await;
    }

    /// Whether the agent's turns, lists and history loads offer ACP v1.
    pub(crate) fn v2_refused(&self, key: &str) -> bool {
        self.lock().caches.get(key).is_some_and(|c| c.v2_refused)
    }

    /// Stores what an offer of ACP v2 found: `refused` when it was answered
    /// with version 1 or an error. Written only into the cache of the entry
    /// that `fingerprint` launched, never a new one, and only when it changes.
    pub(crate) async fn record_v2(&self, key: &str, fingerprint: &str, refused: bool) {
        // Nothing to write is the usual case: it does not wait behind another write.
        let settled = |c: &AgentCache| c.fingerprint != fingerprint || c.v2_refused == refused;
        if self.lock().caches.get(key).is_none_or(settled) {
            return;
        }
        let _write = self.writes.lock().await;
        let cache = {
            let mut inner = self.lock();
            let Some(cache) = inner
                .caches
                .get_mut(key)
                .filter(|c| c.fingerprint == fingerprint && c.v2_refused != refused)
            else {
                return;
            };
            cache.v2_refused = refused;
            cache.clone()
        };
        self.persist(key, &cache).await;
    }

    /// `outcome`: a turn's outcome, which a probe running meanwhile then does not overwrite.
    pub(crate) async fn write_cache(
        &self,
        key: &str,
        since: u64,
        outcome: bool,
        f: impl FnOnce(&mut AgentCache) + Send,
    ) {
        let _write = self.writes.lock().await;
        let cache = {
            let mut inner = self.lock();
            if since != self.sign_in_count(key) {
                return;
            }
            let Some(fingerprint) = inner
                .settings
                .agents
                .get(key)
                .filter(|e| !e.disabled)
                .map(AgentEntry::fingerprint)
            else {
                return;
            };
            let cache = inner
                .caches
                .entry(key.to_string())
                .or_insert_with(|| AgentCache::new(&fingerprint));
            f(cache);
            let cache = cache.clone();
            if outcome {
                *inner.outcomes.entry(key.to_string()).or_default() += 1;
            }
            cache
        };
        self.persist(key, &cache).await;
    }

    pub fn host(&self) -> &Arc<dyn Host> {
        &self.host
    }

    /// `(idle_timeout, turn_idle_timeout)`.
    pub async fn settings(&self) -> (Duration, Duration) {
        let inner = self.lock();
        (
            inner.settings.idle_timeout,
            inner.settings.turn_idle_timeout,
        )
    }

    /// The bridge for this built-in while its setting is on.
    pub(crate) fn app_server_of(&self, entry: &AgentEntry) -> Option<crate::route::Direct> {
        crate::builtin::app_server(self.options.builtins, entry)
            .filter(|direct| direct.enabled(&self.lock().settings))
    }

    fn gateway(&self) -> Option<crate::gateway::Gateway> {
        self.lock().settings.gateway.clone()
    }

    /// The agents that started without the gateway's models, once it answers.
    async fn models_are_back(&self) -> HashSet<String> {
        let without = (self.without_models.lock())
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if without.is_empty() || self.offers.again(|| self.gateway()).await.is_none() {
            return HashSet::new();
        }
        without
    }

    pub(crate) fn profile_home(&self, entry: &AgentEntry, kind: Profile) -> PathBuf {
        // Entry keys have already passed check_agent (lowercase ids).
        let (root, default) = match kind {
            Profile::Fx => (&self.options.fx_profiles, "data/acp-client/fx"),
            Profile::Goose => (&self.options.goose_profiles, "data/acp-client/goose"),
        };
        root.clone()
            .unwrap_or_else(|| iii_worker_paths::resolve_path(default))
            .join(&entry.key)
    }

    /// An existing model of the person's takes precedence over a name we add.
    pub(crate) fn profile_model(&self, entry: &AgentEntry, model: Option<&str>) -> Option<String> {
        Profile::of(entry)?;
        let name = model?;
        let id = crate::gateway::profile::picked(name)?;
        let inner = self.lock();
        inner.settings.gateway.as_ref()?;
        let own = inner.caches.get(&entry.key).and_then(AgentCache::model);
        if own.is_some_and(|m| m.values.iter().any(|(value, _)| value == name)) {
            return None;
        }
        Some(id.to_string())
    }

    pub(crate) async fn offer(
        &self,
        entry: &AgentEntry,
        probe: bool,
    ) -> Option<Arc<crate::gateway::Offer>> {
        let offer = self.offers.of(|| self.gateway()).await;
        let mut without = self
            .without_models
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if offer.is_none() && self.gateway().is_some() {
            without.insert(entry.key.clone());
        } else if probe {
            without.remove(&entry.key);
        }
        offer
    }

    /// Adds the models of the person's gateway to what `entry` starts with, if
    /// it is an agent that takes them. What it returns must outlive the start.
    /// Without them the agent has its own models, as before.
    pub(crate) async fn give_gateway(
        &self,
        entry: &AgentEntry,
        route: Route,
        path: Option<&str>,
        env: &mut BTreeMap<String, String>,
        probe: bool,
    ) -> Option<crate::gateway::Handed> {
        let opencode = crate::habits::Habits::opencode_acp(entry);
        let kilo = crate::habits::Habits::kilo_acp(entry);
        if !opencode && !kilo && !route.is_pi() {
            return None;
        }
        let offer = self.offer(entry, probe).await?;
        if opencode {
            let folder = crate::probe::temp_folder().ok()?;
            let spec = crate::process::SpawnSpec {
                command: &entry.command,
                args: &[],
                env,
                engine_url: None,
                iii_env: &[],
                session: None,
                path,
                cwd: folder.path(),
                also: &[],
            };
            // OpenCode 1 writes its settings another way.
            if !crate::opencode::installed(&spec).await {
                return None;
            }
        }
        let handed = match opencode {
            true => offer.to_opencode(env),
            false if kilo => offer.to_kilo(env),
            false => offer.to_pi(env),
        };
        handed
            .inspect_err(|why| {
                tracing::warn!(agent = %entry.key, %why, "the gateway's models were not handed over");
            })
            .ok()
    }

    /// OpenCode keeps its own ACP commands for discovery, sign-in and
    /// stored sessions. Only the chat needs a long-lived server.
    pub(crate) fn route(&self, entry: &AgentEntry) -> Route {
        Route {
            direct: self
                .app_server_of(entry)
                .filter(|d| !matches!(d, crate::route::Direct::OpenCode(_))),
            missing: missing_adapter(self.options.builtins, entry),
            asks: false,
        }
    }

    /// pi RPC has no list or history replay. Keep import through an
    /// installed adapter, without downloading one just to show the list.
    pub(crate) fn import_route(&self, entry: &AgentEntry) -> Route {
        let mut route = self.route(entry);
        if route.is_pi()
            && route.missing.is_none()
            && crate::builtin::fallback_of(self.options.builtins, entry).is_none()
        {
            route.direct = None;
        }
        route
    }

    /// The `III_URL` agents get: the engine's, unless `iii_cli` is off.
    pub(crate) fn iii_url(&self) -> Option<String> {
        let on = self.lock().settings.iii_cli;
        self.options.engine_url.clone().filter(|_| on)
    }

    /// What an agent's command is looked up on and its `PATH`, unless its
    /// entry's `env` sets one. Built when used, so a CLI installed into a
    /// usual folder since boot is found.
    pub fn agent_path(&self) -> Option<String> {
        let on = self.lock().settings.login_shell_path;
        self.agent_path_with(on)
    }

    /// The agent PATH of `entry`. A built-in's starts with the folder of the
    /// file it runs, so a CLI found through the shell PATH finds its own
    /// `node` before an older one on the worker PATH.
    pub(crate) fn agent_path_for(&self, entry: &AgentEntry) -> Option<String> {
        let path = self.agent_path();
        if !entry.builtin {
            return path;
        }
        let folder = Path::new(&entry.command).parent().and_then(Path::to_str);
        build(folder, path.as_deref(), &[])
    }

    /// The worker PATH, then the last shell PATH read when
    /// `login_shell_path`, then the usual folders that are usable now.
    fn agent_path_with(&self, login_shell_path: bool) -> Option<String> {
        let paths = &self.options.paths;
        let worker = paths.worker.clone().or_else(|| std::env::var("PATH").ok());
        if cfg!(windows) {
            return build(worker.as_deref(), None, &[]);
        }
        let shell = if login_shell_path {
            self.lock().shell.path.clone()
        } else {
            None
        };
        let folders = usable_folders(&paths.well_known, paths.home.as_deref());
        build(worker.as_deref(), shell.as_deref(), &folders)
    }

    /// Read per request, so a change reaches agents that are already running.
    pub(crate) fn auto_allow(&self) -> AutoAllow {
        self.lock().settings.auto_allow
    }

    /// Fails closed when the entry could not be re-read. Waits for an apply
    /// in flight, so an older read cannot turn the switch back on after it.
    pub(crate) async fn turn_auto_allow_off(self: &Arc<Self>) {
        let _applying = self.applying.lock().await;
        self.lock().settings.auto_allow = AutoAllow::Unread;
        self.tell_level();
    }

    /// True while `key` has an enabled entry.
    pub(crate) fn is_enabled(&self, key: &str) -> bool {
        self.snapshot(key).is_ok()
    }

    pub(crate) fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    pub async fn shutdown(&self) {
        // First: an apply, probe or recheck after the registry is cleared
        // would register the agents again and start their CLIs.
        self.closing.store(true, Ordering::SeqCst);
        let task = self
            .rechecks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
        self.end_all_sign_ins().await;
        self.stop_all().await;
        self.registry.clear().await;
    }
}

fn row(entry: &AgentEntry, cache: Option<&AgentCache>, live_sessions: usize) -> AgentRow {
    let (state, detail) = if entry.disabled {
        ("disabled".to_string(), None)
    } else {
        let described = describe::describe(entry, cache);
        let text = |field: &str| described[field].as_str().map(str::to_string);
        (text("state").unwrap_or_default(), text("detail"))
    };
    let info = cache.and_then(|c| c.agent_info.as_ref());
    // Only a terminal method is checked as the sign-in would: the stored methods come from a process not told that links can be shown, so the sign-in may offer more.
    let can_sign_in = state == "sign_in"
        && cache.is_some_and(|c| {
            c.auth_methods.iter().any(|m| {
                m["type"] != "terminal"
                    || !crate::sign_in::usable(std::slice::from_ref(m), &[]).is_empty()
            })
        });
    let can_sign_out = state == "ready" && cache.is_some_and(crate::sign_in::signs_out);
    AgentRow {
        agent: entry.key.clone(),
        harness: entry.harness_id(),
        name: entry.name.clone(),
        command: (cache.filter(|c| c.direct))
            .and_then(|_| crate::builtin::app_server(crate::builtin::BUILTINS, entry))
            .map_or_else(
                || crate::builtin::command_line(entry),
                crate::route::Direct::command_line,
            ),
        state,
        detail,
        agent_name: info.map(|i| i.title.clone().unwrap_or_else(|| i.name.clone())),
        agent_version: info.and_then(|i| i.version.clone()),
        live_sessions,
        builtin: entry.builtin,
        can_sign_in,
        can_sign_out,
    }
}

/// A re-apply of the stored entry would log the same issues again on every
/// shell read and recheck.
fn logs_issues(fresh: bool, new: &[Issue], current: &[Issue]) -> bool {
    fresh || new != current
}

/// The text the running turns of `gone`, an entry `new` no longer enables, end with.
fn gone_reason(gone: &AgentEntry, new: &Settings) -> String {
    let name = &gone.name;
    if new.agents.get(&gone.key).is_some_and(|n| n.disabled) {
        format!("{name} was disabled in the acp-client settings.")
    } else if gone.builtin && !new.auto_detect {
        format!("{name} was turned off in the acp-client settings (`auto_detect`).")
    } else if gone.builtin {
        format!(
            "{name} was removed: the acp-client settings turn it off or run its command under another agent id, or it is no longer installed."
        )
    } else {
        format!("{name} was removed from the acp-client settings.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(message: &str) -> Issue {
        Issue {
            path: "agents.x".into(),
            message: message.into(),
        }
    }

    #[test]
    fn a_reapply_logs_issues_only_when_they_changed() {
        let same = [issue("a")];
        assert!(logs_issues(true, &same, &same));
        assert!(!logs_issues(false, &same, &same));
        assert!(logs_issues(false, &[issue("b")], &same));
    }

    /// Keeps every `state::set` payload.
    #[derive(Default)]
    struct Stored(Mutex<Vec<Value>>);

    #[async_trait::async_trait]
    impl Host for Stored {
        fn register(
            &self,
            _: &crate::host::FunctionDef,
            _: crate::host::Handler,
        ) -> Box<dyn crate::host::Registration> {
            unreachable!("nothing registers")
        }
        async fn call(&self, id: &str, payload: Value, _: u64) -> Result<Value, String> {
            assert_eq!(id, "state::set");
            self.0.lock().unwrap().push(payload);
            Ok(Value::Null)
        }
    }

    /// A manager with the one enabled agent `x`, cached when `cached`.
    fn with_agent(cached: bool) -> (Arc<Stored>, Arc<Manager>, String) {
        let host = Arc::new(Stored::default());
        let manager = Manager::new(host.clone(), ManagerOptions::default());
        let raw = serde_json::json!({"agents": {"x": {"command": "fake-agent"}}});
        let fingerprint = {
            let mut inner = manager.lock();
            inner.settings = parse(&RawConfig::from_value(&raw));
            let fingerprint = inner.settings.agents["x"].fingerprint();
            if cached {
                inner
                    .caches
                    .insert("x".into(), AgentCache::new(&fingerprint));
            }
            fingerprint
        };
        (host, manager, fingerprint)
    }

    #[test]
    fn the_rows_say_what_can_be_done() {
        use ProbeStatus::{Failed, Ready, SignIn};
        let entry = crate::config::check_agent("x", &serde_json::json!({"command": "x"})).unwrap();
        let login = serde_json::json!({"id": "login"});
        let terminal = serde_json::json!({"id": "t", "type": "terminal"});
        let broken = serde_json::json!({"id": "t", "type": "terminal", "env": "A=1"});
        let no_id = serde_json::json!({"type": "terminal"});
        // (status, protocol, methods, logout) -> (can_sign_in, can_sign_out)
        let table = [
            (SignIn, 1, vec![login.clone()], false, (true, false)),
            // The app runs a terminal on unix only.
            (
                SignIn,
                1,
                vec![terminal.clone()],
                false,
                (cfg!(unix), false),
            ),
            (
                SignIn,
                1,
                vec![terminal.clone(), login.clone()],
                false,
                (true, false),
            ),
            // One the sign-in could not run.
            (SignIn, 1, vec![broken.clone()], false, (false, false)),
            (SignIn, 1, vec![no_id], false, (false, false)),
            (
                SignIn,
                1,
                vec![broken.clone(), login.clone()],
                false,
                (true, false),
            ),
            (SignIn, 1, vec![], false, (false, false)),
            (SignIn, 2, vec![login.clone()], true, (true, false)),
            (Ready, 1, vec![login.clone()], false, (false, false)),
            (Ready, 1, vec![], true, (false, true)),
            (Ready, 2, vec![login.clone()], false, (false, true)),
            (Ready, 2, vec![terminal.clone()], false, (false, true)),
            (Ready, 2, vec![], false, (false, false)),
            (Failed, 1, vec![login.clone()], true, (false, false)),
        ];
        for (status, protocol, methods, logout, can) in table {
            let mut cache = AgentCache::new(&entry.fingerprint());
            cache.status = status;
            cache.protocol_version = Some(protocol);
            cache.auth_methods = methods.clone();
            cache.caps.logout = logout;
            let row = row(&entry, Some(&cache), 0);
            let case = (status, protocol, methods, logout);
            assert_eq!((row.can_sign_in, row.can_sign_out), can, "{case:?}");
        }
        let none = row(&entry, None, 0);
        assert!(!none.can_sign_in && !none.can_sign_out);
    }

    #[tokio::test]
    async fn a_v2_refusal_from_another_launch_is_dropped() {
        let (host, manager, _) = with_agent(true);
        manager.record_v2("x", "an-older-launch", true).await;
        assert!(!manager.v2_refused("x"));
        assert!(host.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_v2_refusal_with_no_cache_makes_none() {
        let (host, manager, fingerprint) = with_agent(false);
        manager.record_v2("x", &fingerprint, true).await;
        assert!(manager.cache("x").await.is_none());
        assert!(host.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_v2_refusal_from_the_cached_launch_is_stored() {
        let (host, manager, fingerprint) = with_agent(true);
        manager.record_v2("x", &fingerprint, true).await;
        assert!(manager.v2_refused("x"));
        let stored = host.0.lock().unwrap().clone();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0]["key"], "x");
        assert_eq!(stored[0]["value"]["v2_refused"], true);
    }
}
