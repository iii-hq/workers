//! Egress routes: a way out to the internet through a chosen exit node, for
//! the programs that are pointed at it, not the whole host.
//!
//! Each route runs a userspace `tailscaled` of its own (its own node on the
//! tailnet, its own state, no TUN, no root) with the route's exit node fixed.
//! Callers connect to the route's SOCKS5 port on loopback. That port is the
//! worker's gate, not the daemon's: it forwards a connection to the daemon's
//! own SOCKS5 listener only while the route is up (its daemon runs, its exit
//! node is in use and online) and refuses it otherwise. A daemon that has just
//! started, before its exit node takes effect, is never reachable through the
//! gate. Two things can still leave directly: name lookups, when the exit node offers no DNS, and
//! what is sent in the moment between a node stopping, its exit node withdrawing its routes, or
//! someone else changing its exit node, and the daemon saying so ([`gate`]). Neither can on a
//! confined route ([`confine`]). The
//! gate's ports are the worker's from the
//! moment the route is defined ([`listeners`]), so no other local process can take them first.

pub mod config;
mod confine;
mod connect;
mod daemon;
pub mod decide;
pub mod exit_address;
pub mod functions;
mod gate;
pub mod listeners;
mod node_key;
pub mod routes;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::process::Command;
use tokio::task::JoinHandle;

use self::config::RouteConfig;
use self::confine::{Confinement, Only, Trouble};
use self::decide::{OnlineSince, Status, choose, parse_status};
use self::gate::{Gate, Upstream};
use self::listeners::{Kind, Listeners, Listening};
use crate::api::{Api, EngineCall};
use crate::config::{SharedConfig, WorkerConfig};

/// Where a route stands, as `tailscale::egress::status` reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RouteState {
    /// Route name.
    pub route: String,
    /// Traffic through `proxy` leaves at the exit node now.
    pub up: bool,
    /// The route's own `tailscaled` runs (it starts nothing while its node has no state yet and
    /// its auth key is missing).
    pub daemon: bool,
    /// That daemon cannot connect past its exit node, whatever state its node is in: it runs under
    /// the kernel's rules (`confined` in the route's settings). Those can still change unless the
    /// route is `locked`.
    pub confined: bool,
    /// Why the route is not up.
    pub reason: Option<String>,
    /// The route's SOCKS5 proxy (`socks5h`: the route's node resolves names, through the exit
    /// node when it offers DNS).
    pub proxy: String,
    /// The route's HTTP proxy, when it has one.
    pub http_proxy: Option<String>,
    /// Whether the worker holds the route's ports and accepts on them now. It binds them as soon
    /// as the route is defined, so a program pointed at `proxy` reaches this worker's gate and
    /// nothing else; `reason` says why when it could not.
    pub listening: Listening,
    /// The exit node the route uses or is waiting for.
    pub exit_node: ExitNodeState,
    /// All exit nodes in the order the route lists them.
    pub exit_nodes: Vec<ListedExitNode>,
    /// What caused the last change to the route's availability or choice of exit node.
    pub cause: Cause,
    /// Unix seconds since `up` last changed.
    pub since: u64,
}

impl RouteState {
    fn went_down(&mut self) {
        if std::mem::replace(&mut self.up, false) {
            self.since = now_unix();
        }
    }
}

/// Why a route's state last changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Cause {
    /// The worker started the route.
    Started,
    /// The exit node in use went down (offline, or its node stopped answering).
    ExitNodeDown,
    /// The route came up: its exit node is online and in use, for the first time or again.
    ExitNodeBack,
    /// The route moved to the next exit node in its list.
    SwitchedOver,
    /// The route returned to an earlier exit node after it had been back long enough.
    SwitchedBack,
    /// Probes through the exit node failed: it looks online but passes no traffic.
    ProbeFailed,
    /// Someone chose the exit node with `tailscale::egress::use`.
    ByHand,
    /// The route's exit node was changed outside this worker; the worker puts its choice back.
    Outside,
}

/// What `step` learned from the route and its daemon.
#[derive(Default, Clone, Copy)]
struct Hint<'a> {
    status: Option<&'a Status>,
    outside: bool,
    by_hand: bool,
    probe_failed: bool,
    /// The gate has been closed since a pass last opened it.
    closed: bool,
}

/// Why a route is down whose gate closed since the last pass.
const GATE_CLOSED: &str =
    "the route's gate is closed: its node changed, or the worker has not read it lately";

#[derive(Default)]
struct Probe {
    last: Option<Instant>,
    /// How many probes through `of` failed in a row.
    streak: u32,
    /// The exit node last probed.
    of: Option<String>,
    /// The exit node the last passing probe went through, since the daemon last started, and the
    /// gate's epoch then: it proves nothing once the bus has closed the gate, as the node may
    /// have used another exit node before the worker heard of it.
    passed_through: Option<(String, u64)>,
    failed: decide::Failed,
}

impl Probe {
    /// Whether a probe through `node` passed and the gate has not been closed by the bus since.
    fn passed(&self, node: &str, epoch: u64) -> bool {
        self.passed_through
            .as_ref()
            .is_some_and(|(through, at)| through == node && *at == epoch)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExitNodeState {
    /// The exit node's name as the route's settings give it.
    pub name: String,
    /// Whether it is online.
    pub online: bool,
    /// Whether the route's node uses it now.
    pub in_use: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ListedExitNode {
    /// The name as given in the route's settings.
    pub name: String,
    /// Whether the route's node sees it online, or null if status is unavailable or the name does
    /// not identify exactly one peer.
    pub online: Option<bool>,
}

fn listed_exit_nodes(route: &RouteConfig, status: Option<&Status>) -> Vec<ListedExitNode> {
    route
        .exit_nodes
        .iter()
        .map(|name| ListedExitNode {
            name: name.clone(),
            online: status
                .and_then(|s| decide::find_peer(s, name))
                .map(|peer| peer.online),
        })
        .collect()
}

/// An egress route's state when it changed.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RouteChanged {
    /// Identifies this change, including when it is delivered again.
    pub event_id: String,
    #[serde(flatten)]
    pub state: RouteState,
}

pub type Emit = Arc<dyn Fn(RouteChanged) + Send + Sync>;

/// An exit node chosen with `tailscale::egress::use`.
struct ByHand {
    node: String,
    hold: Duration,
    /// Set by the first pass that steers by it: whatever holds that pass up costs no time.
    until: Option<Instant>,
}

struct Runtime {
    config: RouteConfig,
    child: Option<daemon::Daemon>,
    /// What keeps the daemon of a confined route from connecting past its exit node.
    confinement: Option<Confinement>,
    /// The daemon's own SOCKS5 port, behind the gate; picked at each start.
    inner_port: u16,
    /// The daemon's own HTTP proxy port, behind the HTTP gate.
    inner_http_port: Option<u16>,
    /// The route's state folder and daemon binary when it started; a change restarts it.
    dir: PathBuf,
    binary: String,
    gate: Arc<Gate>,
    /// How often the gate had been closed when a pass last opened it.
    opened_after: Option<u64>,
    /// The watch on the daemon's bus.
    tasks: Vec<JoinHandle<()>>,
    by_hand: Option<ByHand>,
    /// The exit node this worker last set on the daemon.
    last_set: Option<String>,
    probe: Probe,
    next_start: Instant,
    failures: u32,
    /// When the node last began to sign in, and how that went.
    last_login: Option<(Instant, Result<(), String>)>,
    /// How long after that it may try again.
    login_again: Duration,
    /// When a confined route's stopped node was last started again.
    last_up: Option<Instant>,
    /// The node has been seen signed in ([`JOINED`] is written).
    joined: bool,
    /// The node has the host name the route's settings give it.
    named: bool,
    online_since: OnlineSince,
}

impl Runtime {
    /// Closes the gate (cutting what it forwards) and stops the bus watch, waiting for it to end
    /// until `until` at most, and hands over the daemon for the caller to stop
    /// ([`daemon::stop_all`]). The gate's ports stay with [`Listeners`].
    async fn close(mut self, until: tokio::time::Instant) -> Option<daemon::Daemon> {
        self.gate.close();
        let tasks = std::mem::take(&mut self.tasks);
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            let _ = tokio::time::timeout_at(until, task).await;
        }
        self.child.take()
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.gate.close();
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// A route that waits for its auth key.
#[derive(Clone)]
struct Waiting {
    /// When the key was last looked for, and where.
    since: Instant,
    auth_key: String,
    tag: String,
    reason: String,
}

/// A running route's gate and the daemon's own proxy ports behind it.
struct Behind {
    /// The route's settings when it started.
    config: RouteConfig,
    gate: Arc<Gate>,
    socks5: u16,
    http: Option<u16>,
    only: Only,
}

pub struct Egress {
    config: SharedConfig,
    engine: EngineCall,
    /// The admin API, for the keys of routes with a `tag`.
    api: Arc<Api>,
    emit: Emit,
    runtimes: tokio::sync::Mutex<HashMap<String, Runtime>>,
    states: Arc<RwLock<BTreeMap<String, RouteState>>>,
    http: Mutex<Option<(u16, reqwest::Client)>>,
    /// Routes waiting for their auth key: when it was last looked for, and why it was not there.
    waiting: Mutex<HashMap<String, Waiting>>,
    /// Each running route's gate: open while the route is up. Closing it, or dropping it with
    /// the route, also cuts every connection the gate forwards.
    gates: Arc<Mutex<HashMap<String, Behind>>>,
    /// The routes whose `tailscaled` runs.
    daemons: Mutex<std::collections::HashSet<String>>,
    /// Every defined route's gate ports, held whether or not the route runs.
    listeners: Listeners,
    /// Held while a call changes the stored routes, so two at once cannot pick one port or undo
    /// each other.
    saving: tokio::sync::Mutex<()>,
    /// Starts a pass now, after the settings changed.
    wake: Arc<tokio::sync::Notify>,
    /// Held for the whole of a pass, so [`Egress::shutdown`] knows when one under way has ended.
    passes: tokio::sync::Mutex<()>,
    /// Set by [`Egress::shutdown`]: a pass under way ends at its next wait, and no pass runs and
    /// no daemon starts from then on.
    stopping: tokio::sync::watch::Sender<bool>,
    /// The loop [`Egress::spawn`] started, and the pass it runs now.
    looping: Mutex<Option<JoinHandle<()>>>,
    pass: Mutex<Option<tokio::task::AbortHandle>>,
    /// Starts the routes' daemons so they do not outlive the worker.
    spawner: daemon::Spawner,
}

/// How long [`Egress::shutdown`] waits for a cancelled pass to let go of the routes before it
/// stops every daemon the worker started by its pid instead ([`daemon::stop_listed`]). Then come
/// [`daemon::GRACE`] and [`daemon::REAP`] for the daemons, either way, so a shutdown takes at
/// most [`SHUTDOWN_BOUND`]: five seconds. The worker then gives its engine connection up to
/// [`crate::ENGINE_GOODBYE`] to close, so it exits within [`crate::STOP_BOUND`] of a stop
/// signal, six seconds, inside a supervisor's usual ten.
const PASS_END: Duration = Duration::from_secs(1);

/// How long a route stopped by a pass waits for its bus watch, aborted, to end.
const TASK_END: Duration = Duration::from_secs(1);

/// The longest [`Egress::shutdown`] takes: [`PASS_END`] for the passes to end, then
/// [`daemon::GRACE`] and [`daemon::REAP`] for the daemons.
pub const SHUTDOWN_BOUND: Duration = PASS_END
    .saturating_add(daemon::GRACE)
    .saturating_add(daemon::REAP);

/// How long the route daemons being stopped have, together, after SIGTERM before they are killed.
pub const DAEMON_GRACE: Duration = daemon::GRACE;

/// SIGKILLs every route daemon this worker started and has not reaped, and ends the process with
/// `code` at once: for a second stop signal, which does not wait for the orderly stop.
pub fn kill_daemons_and_exit(code: i32) -> ! {
    daemon::kill_listed_and_exit(code)
}

/// The file in a route's state folder that says its node has signed in. `tailscaled` writes its
/// own state file as it starts, signed in or not.
const JOINED: &str = "joined";

/// How often a route that cannot start yet looks for its auth key again.
const KEY_RECHECK: Duration = Duration::from_secs(60);

/// How long after a sign-in began the route's node may try again; [`KEY_AGAIN`] once a key was,
/// or may have been, made for it, so a node that cannot sign in does not have the worker make
/// one every minute.
const SIGN_IN_AGAIN: Duration = Duration::from_secs(60);
const KEY_AGAIN: Duration = Duration::from_secs(10 * 60);

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn proxy_url(port: u16) -> String {
    format!("socks5h://127.0.0.1:{port}")
}

impl Egress {
    pub fn new(config: SharedConfig, engine: EngineCall, emit: Emit) -> Self {
        Self {
            api: Arc::new(Api::new(config.clone(), engine.clone())),
            config,
            engine,
            emit,
            runtimes: tokio::sync::Mutex::new(HashMap::new()),
            states: Arc::new(RwLock::new(BTreeMap::new())),
            http: Mutex::new(None),
            waiting: Mutex::new(HashMap::new()),
            gates: Arc::new(Mutex::new(HashMap::new())),
            daemons: Mutex::new(std::collections::HashSet::new()),
            listeners: Listeners::default(),
            saving: tokio::sync::Mutex::new(()),
            wake: Arc::default(),
            passes: tokio::sync::Mutex::new(()),
            stopping: tokio::sync::watch::channel(false).0,
            looping: Mutex::new(None),
            pass: Mutex::new(None),
            spawner: daemon::Spawner::default(),
        }
    }

    /// Starts a pass now: the settings changed.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// A route's way through its daemon, for its gates.
    fn upstream(&self, route: &str, kind: Kind) -> Upstream {
        let gates = self.gates.clone();
        let route = route.to_string();
        Arc::new(move || {
            let gates = gates.lock().unwrap();
            let behind = gates.get(&route)?;
            let port = match kind {
                Kind::Socks5 => Some(behind.socks5),
                Kind::Http => behind.http,
            }?;
            Some((behind.gate.admit()?, port, behind.only.clone()))
        })
    }

    /// Whether the worker holds the route's ports now, at the ports its settings name.
    fn listening(&self, name: &str, route: &RouteConfig) -> Listening {
        self.listeners
            .listening(name, route.socks5_port, route.http_port)
    }

    pub fn state(&self, route: &str) -> Option<RouteState> {
        let mut state = self.states.read().unwrap().get(route).cloned()?;
        if let Some(config) = self.settings().egress.routes.get(route) {
            state.listening = self.listening(route, config);
            // A settings edit can be visible before the pass has replaced the old daemon.
            let names = state.exit_nodes.iter().map(|node| &node.name);
            if names.ne(&config.exit_nodes)
                || (state.daemon && !self.daemons.lock().unwrap().contains(route))
            {
                state.exit_nodes = listed_exit_nodes(config, None);
            }
        }
        if state.up && (!state.listening.socks || state.listening.http == Some(false)) {
            state.up = false;
            state.reason = Some("the worker does not hold the route's ports now".to_string());
        }
        // Up with its gate closed: the bus closed it since the last pass, or passes stopped
        // renewing its lease. Either way nothing goes through it.
        if state.up
            && !self
                .gates
                .lock()
                .unwrap()
                .get(route)
                .is_some_and(|behind| behind.gate.is_open())
        {
            state.up = false;
            state.reason = Some(GATE_CLOSED.to_string());
        }
        Some(state)
    }

    /// The engine calls the worker makes (settings, secrets).
    pub fn engine(&self) -> &EngineCall {
        &self.engine
    }

    pub fn settings(&self) -> WorkerConfig {
        (**self.config.load()).clone()
    }

    /// Runs [`Egress::tick`] every `egress.check_seconds`, until [`Egress::shutdown`].
    pub fn spawn(self: &Arc<Self>) {
        if self.stopping() {
            return;
        }
        let egress = self.clone();
        let looping = tokio::spawn(async move {
            loop {
                // A pass that panics ends that pass, not the loop; gates it did not renew close
                // when their lease runs out.
                let pass = egress.clone();
                let running = tokio::spawn(async move { pass.tick().await });
                *egress.pass.lock().unwrap() = Some(running.abort_handle());
                let outcome = running.await;
                egress.pass.lock().unwrap().take();
                match outcome {
                    Err(error) if error.is_panic() => {
                        tracing::error!(%error, "an egress pass failed")
                    }
                    Err(_) => return,
                    Ok(()) => {}
                }
                let seconds = egress.config.load().egress.check_seconds.max(1);
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(seconds)) => {}
                    _ = egress.wake.notified() => {}
                }
            }
        });
        if let Some(previous) = self.looping.lock().unwrap().replace(looping) {
            previous.abort();
        }
    }

    /// Whether [`Egress::shutdown`] has begun.
    pub fn stopping(&self) -> bool {
        *self.stopping.borrow()
    }

    /// Stops every route for good, before the worker exits: the pass loop and any pass under
    /// way (whoever started it, cut at its next wait: a probe, a CLI call, an engine call), every
    /// route's gate (cutting what it forwards), every bus watch, and every
    /// daemon (SIGTERM to all at once, SIGKILL to those still running after [`daemon::GRACE`],
    /// reaped, their pidfiles gone), and lets go of the gates' ports. It takes at most
    /// [`SHUTDOWN_BOUND`], also while a pass waits on a file or another program; should a pass
    /// not end in time, the daemons are stopped by their pids. No pass runs and no daemon starts after it. A
    /// second call does nothing.
    pub async fn shutdown(&self) {
        if !self
            .stopping
            .send_if_modified(|stopping| !std::mem::replace(stopping, true))
        {
            return;
        }
        // The loop, the passes and the routes' own tasks share PASS_END.
        let passes_end = tokio::time::Instant::now() + PASS_END;
        let looping = self.looping.lock().unwrap().take();
        if let Some(looping) = looping {
            looping.abort();
            let _ = tokio::time::timeout_at(passes_end, looping).await;
        }
        if let Some(pass) = self.pass.lock().unwrap().take() {
            pass.abort();
        }
        // Every pass has been told to stop; each lets go of the routes at its next wait.
        let routes = tokio::time::timeout_at(passes_end, async {
            let passes = self.passes.lock().await;
            (passes, self.runtimes.lock().await)
        })
        .await;
        let mut daemons = Vec::new();
        match routes {
            Ok((_passes, mut runtimes)) => {
                self.gates.lock().unwrap().clear();
                for (name, runtime) in runtimes.drain() {
                    self.daemons.lock().unwrap().remove(&name);
                    daemons.extend(runtime.close(passes_end).await);
                }
                daemon::stop_all(daemons).await;
            }
            Err(_) => {
                tracing::error!(
                    "an egress pass did not end in time; stopping every route daemon by its pid"
                );
                // The stuck pass still holds the routes, so nothing else closes their gates.
                for behind in std::mem::take(&mut *self.gates.lock().unwrap()).into_values() {
                    behind.gate.close();
                }
                daemon::stop_listed().await;
            }
        }
        // The gates' tasks, aborted, are waited for until the daemons' own bound at most, so
        // the shutdown stays within SHUTDOWN_BOUND.
        self.listeners
            .shutdown(passes_end + daemon::GRACE + daemon::REAP)
            .await;
        tracing::info!("egress routes stopped");
    }

    /// One pass over every route: start what should run, stop what should not,
    /// read each daemon, steer its exit node, and publish what changed. A pass under way when
    /// [`Egress::shutdown`] begins ends at its next wait.
    pub async fn tick(&self) {
        let mut stopping = self.stopping.subscribe();
        tokio::select! {
            biased;
            _ = stopping.wait_for(|stopping| *stopping) => {}
            () = self.pass() => {}
        }
    }

    async fn pass(&self) {
        let _pass = self.passes.lock().await;
        if self.stopping() {
            return;
        }
        let settings = self.settings();
        let mut runtimes = self.runtimes.lock().await;
        let restarted: Vec<String> = runtimes
            .iter()
            .filter(|(name, runtime)| {
                settings.egress.routes.get(*name) != Some(&runtime.config)
                    || runtime.dir != settings.egress.state_root().join(name)
                    || runtime.binary != settings.egress.tailscaled_binary
            })
            .map(|(name, _)| name.clone())
            .collect();
        let mut stopped = Vec::new();
        for name in &restarted {
            // Its gate closes before a new runtime opens another; its ports stay held.
            self.gates.lock().unwrap().remove(name);
            self.daemons.lock().unwrap().remove(name);
            if let Some(runtime) = runtimes.remove(name) {
                stopped.extend(runtime.close(tokio::time::Instant::now() + TASK_END).await);
            }
        }
        // All at once: one grace for them all, not one each.
        daemon::stop_all(stopped).await;
        // Every defined route's ports, before any route starts: held from now on, closed until
        // its gate opens. Ports of removed routes, or old ports of changed ones, go.
        self.listeners
            .reconcile(&settings.egress, |route, kind| self.upstream(route, kind))
            .await;
        {
            let mut states = self.states.write().unwrap();
            states.retain(|name, state| {
                let kept = settings.egress.routes.contains_key(name);
                if !kept {
                    // Its daemon and its ports are gone by now.
                    state.went_down();
                    state.daemon = false;
                    state.confined = false;
                    for node in &mut state.exit_nodes {
                        node.online = None;
                    }
                    state.listening.socks = false;
                    state.listening.http = state.listening.http.map(|_| false);
                    state.reason = Some("the route was removed".to_string());
                    self.emit_change(state.clone());
                }
                kept
            });
            // A route whose settings changed starts over: down until its new daemon has its exit
            // node, so the new gate never forwards on the old daemon's word.
            for name in &restarted {
                if let Some(state) = states.get_mut(name)
                    && (state.up || state.daemon)
                {
                    // Its daemon went with its runtime.
                    state.daemon = false;
                    state.confined = false;
                    state.went_down();
                    state.exit_nodes = listed_exit_nodes(&settings.egress.routes[name], None);
                    state.reason =
                        Some("the route's settings changed; it is starting again".to_string());
                    self.emit_change(state.clone());
                }
            }
        }
        for (name, route) in &settings.egress.routes {
            if !runtimes.contains_key(name) {
                if let Some(other) = route.unknown() {
                    let reason = format!("`{other}` is not a setting of an egress route");
                    self.publish(name, route, None, false, Some(reason), Hint::default());
                    continue;
                }
                // A route whose ports are not all the worker's never opens; a later pass binds
                // them again.
                if let Some(reason) = self.listeners.failure(name) {
                    self.publish(name, route, None, false, Some(reason), Hint::default());
                    continue;
                }
                let dir = settings.egress.state_root().join(name);
                let socket = dir.join("tailscaled.sock");
                if !socket_path_fits(&socket) {
                    let reason = format!(
                        "the path {} is too long for the daemon's socket: set a shorter egress.state_dir",
                        socket.display()
                    );
                    self.publish(name, route, None, false, Some(reason), Hint::default());
                    continue;
                }
                // A route whose node has no state yet starts no daemon until its auth key is
                // there; its ports are held all the same.
                let state = dir.join("tailscaled.state");
                let has_state = blocking(move || state.exists()).await.unwrap_or(false);
                if !has_state && let Err(reason) = self.key_ready(name, route).await {
                    self.publish(name, route, None, false, Some(reason), Hint::default());
                    continue;
                }
                match self.start_runtime(&settings, name, route).await {
                    Ok(runtime) => {
                        runtimes.insert(name.clone(), runtime);
                    }
                    Err(reason) => {
                        self.publish(name, route, None, false, Some(reason), Hint::default());
                        continue;
                    }
                }
            }
            let runtime = runtimes.get_mut(name).expect("inserted above");
            self.step(&settings, name, runtime).await;
        }
    }

    /// The auth key the route's node signs in with.
    async fn auth_key(&self, route: &RouteConfig) -> Result<String, String> {
        if route.auth_key.is_empty() {
            return Err("the route has no auth_key and no tag".to_string());
        }
        crate::api::secrets::resolve(&self.engine, &route.auth_key).await
    }

    /// Whether the route's auth key resolves, or the worker has a credential to make one with,
    /// asked at most once a minute and logged only when the answer changes.
    async fn key_ready(&self, name: &str, route: &RouteConfig) -> Result<(), String> {
        let previous = self.waiting.lock().unwrap().get(name).cloned();
        if let Some(waiting) = &previous
            && waiting.auth_key == route.auth_key
            && waiting.tag == route.tag
            && waiting.since.elapsed() < KEY_RECHECK
        {
            return Err(waiting.reason.clone());
        }
        // A route with a tag has its key made as its node signs in.
        let ready = if route.tag.is_empty() {
            self.auth_key(route).await.map(drop)
        } else {
            self.can_make_keys().await
        };
        let outcome = ready.map_err(|reason| {
            format!("the route's node has not signed in yet, so nothing is started: {reason}")
        });
        match outcome {
            Ok(()) => {
                self.waiting.lock().unwrap().remove(name);
                Ok(())
            }
            Err(reason) => {
                if previous.as_ref().map(|waiting| &waiting.reason) != Some(&reason) {
                    tracing::warn!(route = name, %reason, "egress route waits for its auth key");
                }
                self.waiting.lock().unwrap().insert(
                    name.to_string(),
                    Waiting {
                        since: Instant::now(),
                        auth_key: route.auth_key.clone(),
                        tag: route.tag.clone(),
                        reason: reason.clone(),
                    },
                );
                Err(reason)
            }
        }
    }

    async fn start_runtime(
        &self,
        settings: &WorkerConfig,
        name: &str,
        route: &RouteConfig,
    ) -> Result<Runtime, String> {
        if self.stopping() {
            return Err("the worker is stopping".to_string());
        }
        let dir = settings.egress.state_root().join(name);
        let socket = dir.join("tailscaled.sock");
        // Closed until a pass finds the route up and its bus says the node runs.
        let gate = Gate::new();
        self.gates.lock().unwrap().insert(
            name.to_string(),
            Behind {
                config: route.clone(),
                gate: gate.clone(),
                socks5: 0,
                http: None,
                only: Only::of(route, None),
            },
        );
        let tasks = vec![tokio::spawn(gate::watch_bus(socket, gate.clone()))];
        Ok(Runtime {
            config: route.clone(),
            child: None,
            confinement: None,
            inner_port: 0,
            inner_http_port: None,
            dir,
            binary: settings.egress.tailscaled_binary.clone(),
            gate,
            opened_after: None,
            tasks,
            by_hand: None,
            last_set: None,
            probe: Probe::default(),
            next_start: Instant::now(),
            failures: 0,
            last_login: None,
            login_again: SIGN_IN_AGAIN,
            last_up: None,
            joined: false,
            named: false,
            online_since: OnlineSince::new(),
        })
    }

    async fn step(&self, settings: &WorkerConfig, name: &str, runtime: &mut Runtime) {
        let route = runtime.config.clone();
        let dir = runtime.dir.clone();
        // Taken before the daemon is read: a close by the bus watch after this point means
        // what is read below may be stale.
        let epoch = runtime.gate.epoch();
        if let Err(reason) = self.ensure_daemon(name, &dir, runtime).await {
            // Nobody saw the exit nodes meanwhile: how long they have been online starts over.
            runtime.online_since.clear();
            return self.publish(name, &route, None, false, Some(reason), Hint::default());
        }
        let folder = dir.clone();
        if let Err(error) = blocking(move || trim_log(&folder))
            .await
            .and_then(|done| done.map_err(|error| error.to_string()))
        {
            tracing::warn!(route = name, %error, "could not shorten the route's log");
        }
        let socket = dir.join("tailscaled.sock");
        let status = match cli(settings, &socket, &["status", "--json"]).await {
            Ok(text) => serde_json::from_str::<Value>(&text)
                .map(|v| parse_status(&v))
                .unwrap_or_default(),
            // `status` exits non-zero while the node is not signed in; its JSON may still say so.
            Err(text) => serde_json::from_str::<Value>(&text)
                .map(|v| parse_status(&v))
                .unwrap_or_default(),
        };
        if route.confined {
            let (folder, wanted) = (dir.clone(), status.needs_logs);
            let running = status.backend_state == "Running";
            let noted = blocking(move || note_logs(&folder, wanted, running)).await;
            // The daemon notes that it is to stop, and does so at some later moment. Said at once,
            // somebody can still connect the two. Once stopped it hears no more of the tailnet, so
            // only starting it tells whether logs are still required.
            let started = match status.backend_state.as_str() {
                "Stopped" if noted.unwrap_or(false) => {
                    Some(self.start_node(settings, &socket, name, runtime).await)
                }
                _ => None,
            };
            if status.needs_logs || started.is_some() {
                let reason = started.filter(|_| !status.needs_logs);
                let reason = reason.unwrap_or_else(|| NEEDS_LOGS.to_string());
                let held = self.last_exit(name);
                let hint = Hint {
                    status: running.then_some(&status),
                    ..Hint::default()
                };
                return self.publish(name, &route, held, false, Some(reason), hint);
            }
        }
        if status.backend_state != "Running" {
            // Closed before anything else: a node that is not running, or one signing in again
            // (which leaves it with no exit node until the next pass), dials directly.
            runtime.gate.shut();
            let choice = choose(
                &route,
                &status,
                runtime.last_set.as_deref(),
                &mut runtime.online_since,
                Instant::now(),
                None,
                &runtime.probe.failed,
            );
            let down = |reason| {
                let held = ExitNodeState {
                    name: choice.node.clone(),
                    online: false,
                    in_use: false,
                };
                self.publish(name, &route, Some(held), false, reason, Hint::default());
            };
            if status.backend_state != "NeedsLogin" {
                return down(choice.reason);
            }
            // A route that was up says it is down before its sign-in, which can take a while.
            if self
                .states
                .read()
                .unwrap()
                .get(name)
                .is_some_and(|state| state.up)
            {
                down(choice.reason.clone());
            }
            let signing_in = self.sign_in(settings, &dir, &socket, name, runtime).await;
            return down(Some(match signing_in {
                Ok(()) => "the route's node is signing in".to_string(),
                Err(reason) => reason,
            }));
        }
        // It runs: its next crash is a first one again.
        runtime.failures = 0;
        if !runtime.joined {
            let file = dir.join(JOINED);
            runtime.joined = blocking(move || std::fs::write(file, ""))
                .await
                .is_ok_and(|r| r.is_ok());
        }
        // Signing in names the node; one that was signed in already keeps the name it had.
        if !runtime.named && !status.hostname.is_empty() {
            let wanted = route.node_hostname(name);
            runtime.named = status.hostname.eq_ignore_ascii_case(&wanted)
                || match cli(settings, &socket, &["set", &format!("--hostname={wanted}")]).await {
                    Ok(_) => true,
                    Err(error) => {
                        tracing::warn!(route = name, %error, "could not set the host name of the route's node");
                        false
                    }
                };
        }
        let current = status
            .peers
            .iter()
            .find(|p| p.in_use)
            .and_then(|p| route.exit_nodes.iter().find(|n| p.is(n)).cloned());
        let now = Instant::now();
        if let Some(chosen) = &mut runtime.by_hand
            && now >= *chosen.until.get_or_insert(now + chosen.hold)
        {
            runtime.by_hand = None;
        }
        // An exit node in use that this worker did not set: someone else changed it.
        // Any peer, in the route's list or not, counts.
        let outside = match (&runtime.last_set, status.peers.iter().find(|p| p.in_use)) {
            (Some(set), Some(peer)) => !peer.is(set),
            _ => false,
        };
        // Another exit node, none, or the worker's own gone from the peers: whatever the bus made of
        // it, and whichever of the two saw it first.
        if runtime
            .last_set
            .as_deref()
            .is_some_and(|set| !decide::uses(&status, set))
        {
            runtime.gate.may_have_dialled();
        }
        let by_hand = runtime.by_hand.as_ref().map(|chosen| chosen.node.clone());
        // After an outside change, steer from the worker's own last choice, so it is put back
        // even when the outside choice is one of the route's own exit nodes.
        let steer_from = if outside {
            runtime.last_set.clone()
        } else {
            current.clone()
        };
        let choice = choose(
            &route,
            &status,
            steer_from.as_deref(),
            &mut runtime.online_since,
            now,
            by_hand.as_deref(),
            &runtime.probe.failed,
        );
        // By the peer, not the name: a route may list one exit node under two names.
        let chosen_in_use = decide::uses(&status, &choice.node);
        if !chosen_in_use {
            let peer = decide::find_peer(&status, &choice.node);
            // Point the node at the chosen exit node only when it can take it: setting an exit
            // node the node does not know fails. Until then the route stays down.
            if let Some(peer) = peer.filter(|p| p.exit_option) {
                // By its Tailscale address: the CLI does not know a peer by its OS host name.
                let flag = format!(
                    "--exit-node={}",
                    peer.addresses.first().unwrap_or(&choice.node)
                );
                // Closed for the switch: nothing goes out through a node `status` does not name.
                runtime.gate.shut();
                match cli(
                    settings,
                    &socket,
                    &["set", &flag, "--exit-node-allow-lan-access=false"],
                )
                .await
                {
                    Ok(_) => runtime.last_set = Some(choice.node.clone()),
                    Err(error) => {
                        tracing::warn!(route = name, %error, "could not set the route's exit node")
                    }
                }
            }
        }
        if chosen_in_use {
            // The node uses what the worker chose (taken over from a daemon that kept its exit
            // node across a restart of this worker, or a fail-over to where an outside change
            // already went): that is the worker's choice now.
            runtime.last_set = Some(choice.node.clone());
        }
        let (mut up, mut reason) = (choice.up, choice.reason);
        let mut probe_failed = false;
        // A node the probes gave up on that is still the one to use is asked again on every pass.
        if route.probe_seconds > 0 && (up || choice.gave_up) {
            // What probes showed about the exit node holds under its other name too, and nothing
            // about another one.
            let in_use =
                |name: &str| decide::find_peer(&status, name).is_some_and(|peer| peer.in_use);
            if let Some((through, _)) = &mut runtime.probe.passed_through
                && in_use(through)
            {
                through.clone_from(&choice.node);
            }
            if !runtime.probe.of.as_deref().is_some_and(in_use) {
                runtime.probe.streak = 0;
            }
            runtime.probe.of = Some(choice.node.clone());
            probe_failed = self
                .probe(settings, &route, &choice.node, epoch, runtime, now)
                .await;
            up = runtime.probe.passed(&choice.node, epoch);
            if up {
                runtime.probe.failed.retain(|name, _| !in_use(name));
            }
            reason = (!up).then(|| {
                if probe_failed || choice.gave_up {
                    decide::no_traffic(&choice.node)
                } else {
                    format!("waiting for a probe through `{}` to pass", choice.node)
                }
            });
        }
        if up && route.http_port != 0 && runtime.gate.dialled() {
            // The daemon's HTTP proxy keeps idle connections for later requests to the same host,
            // one it dialled directly included.
            daemon::stop_all(runtime.child.take().into_iter().collect()).await;
            self.daemons.lock().unwrap().remove(name);
            up = false;
            reason = Some(
                "the route's daemon starts again, to drop connections its HTTP proxy may have made directly"
                    .to_string(),
            );
        }
        let mut closed = false;
        if up {
            let lease = gate::lease(settings.egress.check_seconds, settings.egress.routes.len());
            if let Some(closings) = runtime.gate.open_if(epoch, lease) {
                let before = runtime.opened_after.replace(closings);
                closed = before.is_some_and(|before| before != closings);
            } else {
                up = false;
                reason = Some(if runtime.gate.watching() {
                    "the route's node changed while it was read; reading it again".to_string()
                } else {
                    "the worker does not follow the route daemon's IPN bus yet".to_string()
                });
            }
        }
        let peer = decide::find_peer(&status, &choice.node);
        self.publish(
            name,
            &route,
            Some(ExitNodeState {
                name: choice.node.clone(),
                online: peer.is_some_and(|p| p.online),
                in_use: peer.is_some_and(|p| p.in_use),
            }),
            up,
            reason,
            Hint {
                status: Some(&status),
                outside,
                by_hand: by_hand.is_some(),
                probe_failed,
                closed,
            },
        );
    }

    /// Fetches the check page through the route's daemon when a probe is due. Returns whether
    /// this probe made the exit node count as down. `epoch` is the gate's, taken before the pass
    /// read that the daemon uses `node`.
    async fn probe(
        &self,
        settings: &WorkerConfig,
        route: &RouteConfig,
        node: &str,
        epoch: u64,
        runtime: &mut Runtime,
        now: Instant,
    ) -> bool {
        let probe = &mut runtime.probe;
        let due = !probe.passed(node, epoch)
            || probe.last.is_none_or(|at| {
                now.duration_since(at) >= Duration::from_secs(route.probe_seconds)
            });
        if !due {
            return false;
        }
        probe.last = Some(now);
        let passed = match reqwest::Proxy::all(proxy_url(runtime.inner_port)).and_then(|proxy| {
            reqwest::Client::builder()
                .proxy(proxy)
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(10))
                .build()
        }) {
            Ok(client) => client
                .get(&settings.egress.check_url)
                .send()
                .await
                .is_ok_and(|answer| answer.status().is_success()),
            Err(_) => false,
        };
        // The node changed meanwhile, so the answer may have come through another exit node: it
        // says nothing about this one, good or bad.
        if runtime.gate.epoch() != epoch {
            return false;
        }
        if passed {
            probe.streak = 0;
            probe.passed_through = Some((node.to_string(), epoch));
            return false;
        }
        probe.streak += 1;
        if probe.streak >= route.probe_failures {
            probe.streak = 0;
            probe.passed_through = None;
            probe.failed.insert(node.to_string(), now);
            return true;
        }
        false
    }

    /// Uses the named exit node for the route for that long from when it takes effect, whatever
    /// the route's order says; `None` hands the route back to its settings.
    pub async fn set_by_hand(
        &self,
        route: &str,
        node: Option<(String, Duration)>,
    ) -> Result<(), String> {
        let mut runtimes = self.runtimes.lock().await;
        // Only now: the settings may have changed while this waited.
        routes::unlocked(self, route, None)?;
        let runtime = runtimes.get_mut(route).ok_or_else(|| {
            format!(
                "starting: route `{route}` has not been started yet; ask again in a few seconds"
            )
        })?;
        if let Some((name, _)) = &node
            && !runtime.config.exit_nodes.contains(name)
        {
            return Err(format!(
                "invalid_request: `{name}` is not one of route `{route}`'s exit nodes ({})",
                runtime.config.exit_nodes.join(", ")
            ));
        }
        runtime.by_hand = node.map(|(node, hold)| ByHand {
            node,
            hold,
            until: None,
        });
        Ok(())
    }

    /// Starts the route's daemon when it is not running, with a growing pause after failures.
    async fn ensure_daemon(
        &self,
        name: &str,
        dir: &Path,
        runtime: &mut Runtime,
    ) -> Result<(), String> {
        let trouble = match &runtime.confinement {
            Some(confinement) => confinement.trouble().await,
            None => None,
        };
        match trouble {
            Some(Trouble::Broken(reason)) => {
                runtime.gate.close();
                self.daemons.lock().unwrap().remove(name);
                daemon::stop_all(runtime.child.take().into_iter().collect()).await;
                runtime.confinement = None;
                tracing::warn!(route = name, %reason, "a confined route's daemon starts again");
                let reason = Some(format!("{reason}; the route's daemon starts again"));
                let route = runtime.config.clone();
                // Said, and then done in this pass. The next ones come soon, to see it up again.
                let held = self.last_exit(name);
                self.publish(name, &route, held, false, reason, Hint::default());
                self.hurry();
            }
            Some(Trouble::Unsure(reason)) => return Err(reason),
            None => {}
        }
        if let Some(child) = runtime.child.as_mut() {
            match child.try_wait() {
                Ok(None) => return Ok(()),
                Ok(Some(exit)) => {
                    runtime.child = None;
                    self.daemons.lock().unwrap().remove(name);
                    runtime.failures += 1;
                    runtime.next_start = Instant::now() + backoff(runtime.failures);
                    return Err(format!(
                        "the route's daemon stopped ({exit}); starting it again"
                    ));
                }
                Err(error) => return Err(format!("the route's daemon cannot be read: {error}")),
            }
        }
        if Instant::now() < runtime.next_start {
            return Err("the route's daemon is waiting to start again".to_string());
        }
        if self.stopping() {
            return Err("the worker is stopping".to_string());
        }
        if !cfg!(unix) {
            return Err("egress routes need a Unix host: the gate follows the route's daemon over a Unix socket, so no daemon is started here".to_string());
        }
        let folder = dir.to_path_buf();
        let log = blocking(move || {
            create_private_dir(&folder)
                .map_err(|error| format!("the route's state folder: {error}"))?;
            // A worker killed during a sign-in leaves the key behind.
            drop(KeyFile(folder.join(KEY_FILE)));
            // A daemon left running by a worker that was killed holds the socket and the old
            // proxy port; stop it first, or the new one cannot start.
            daemon::stop_stale(&folder);
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(folder.join(LOG))
                .map_err(|error| format!("the route's log: {error}"))
        })
        .await??;
        // New ones for each start: another process may have taken the last ones meanwhile.
        let no_port = |error: std::io::Error| format!("no port for the route's daemon: {error}");
        runtime.inner_port = free_port().map_err(no_port)?;
        runtime.inner_http_port = match runtime.config.http_port {
            0 => None,
            _ => Some(free_port().map_err(no_port)?),
        };
        // The last daemon's, if there was one, ends here with its proxy.
        runtime.confinement = None;
        if runtime.config.confined {
            let mut taken = runtime.config.ports.clone();
            let page = self.settings().egress.check_port();
            if let Some(port) = page.filter(|port| !taken.is_empty() && !taken.contains(port)) {
                return Err(format!(
                    "the check page is on port {port}, which the confined route may not reach"
                ));
            }
            taken.extend(page);
            let confinement = Confinement::prepare(
                dir.to_path_buf(),
                taken,
                runtime.gate.clone(),
                self.wake.clone(),
            )
            .await?;
            runtime.confinement = Some(confinement);
        }
        if let Some(behind) = self.gates.lock().unwrap().get_mut(name) {
            behind.socks5 = runtime.inner_port;
            behind.http = runtime.inner_http_port;
            behind.only = Only::of(&runtime.config, runtime.confinement.as_ref());
        }
        let mut command = Command::new(&runtime.binary);
        command
            .arg("--tun=userspace-networking")
            .arg(format!("--statedir={}", dir.display()))
            .arg(format!(
                "--socket={}",
                dir.join("tailscaled.sock").display()
            ))
            .arg(format!("--port={}", runtime.config.wireguard_port))
            .arg(format!("--socks5-server=127.0.0.1:{}", runtime.inner_port))
            .args(
                runtime
                    .inner_http_port
                    .map(|port| format!("--outbound-http-proxy-listen=127.0.0.1:{port}")),
            )
            // A confined daemon cannot reach the server it would send its logs to. Without this it
            // keeps up to 50 MB of them for later.
            .args(
                runtime
                    .confinement
                    .is_some()
                    .then_some("--no-logs-no-support"),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log);
        if let Some(confinement) = &mut runtime.confinement {
            confinement.apply(&mut command)?;
        }
        // Not `kill_on_drop`: a dropped [`daemon::Daemon`] kills its daemon itself.
        let child = self.spawner.spawn(dir, command).await.map_err(|error| {
            runtime.failures += 1;
            runtime.next_start = Instant::now() + backoff(runtime.failures);
            format!("could not start `{}`: {error}", runtime.binary)
        })?;
        runtime.child = Some(child);
        self.daemons.lock().unwrap().insert(name.to_string());
        // A new daemon has passed no probe yet, and dialled nothing.
        runtime.probe.passed_through = None;
        runtime.gate.new_daemon();
        // Its socket appears after a moment; this tick reads whatever it answers.
        tokio::time::sleep(Duration::from_millis(300)).await;
        Ok(())
    }

    /// Signs the route's node in with its auth key, at most once a minute (every ten when a key
    /// is made for it); in between it answers how the last attempt went.
    async fn sign_in(
        &self,
        settings: &WorkerConfig,
        dir: &Path,
        socket: &Path,
        name: &str,
        runtime: &mut Runtime,
    ) -> Result<(), String> {
        if let Some((at, outcome)) = &runtime.last_login
            && at.elapsed() < runtime.login_again
        {
            return outcome.clone();
        }
        let at = Instant::now();
        let mut again = SIGN_IN_AGAIN;
        let outcome = self
            .sign_in_now(settings, dir, socket, name, &runtime.config, &mut again)
            .await;
        runtime.login_again = again;
        if outcome.is_ok() {
            // `up --reset` cleared the exit node; the next pass sets and probes it again.
            runtime.last_set = None;
            runtime.probe.passed_through = None;
        }
        runtime.last_login = Some((at, outcome.clone()));
        outcome
    }

    /// Moves every route's last sign-in `by` into the past, as if that time had gone by.
    #[doc(hidden)]
    pub async fn backdate_sign_ins(&self, by: Duration) {
        for runtime in self.runtimes.lock().await.values_mut() {
            if let Some((at, _)) = &mut runtime.last_login {
                *at -= by;
            }
        }
    }

    /// The exit node the route last had, for a state that is about something else.
    fn last_exit(&self, name: &str) -> Option<ExitNodeState> {
        let states = self.states.read().unwrap();
        states.get(name).map(|state| ExitNodeState {
            name: state.exit_node.name.clone(),
            online: false,
            in_use: false,
        })
    }

    /// Runs a pass every two seconds for a minute, for a route that lost its daemon to its
    /// confinement: it is closed for everybody until its new one is seen working, however seldom
    /// passes run.
    fn hurry(&self) {
        let wake = self.wake.clone();
        tokio::spawn(async move {
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_secs(2)).await;
                wake.notify_one();
            }
        });
    }

    /// Starts a confined route's node again, at most once a minute, and says how that stands.
    /// Tailscale leaves it stopped after the tailnet required logs of it ([`note_logs`]). It is
    /// still signed in, so it needs no key. Without an exit node it could connect directly, which
    /// the confinement prevents.
    async fn start_node(
        &self,
        settings: &WorkerConfig,
        socket: &Path,
        name: &str,
        runtime: &mut Runtime,
    ) -> String {
        let now = Instant::now();
        if runtime.last_up.is_none_or(|at| now - at >= RESTART_NODE) {
            runtime.last_up = Some(now);
            runtime.last_set = None;
            runtime.probe.passed_through = None;
            let hostname = format!("--hostname={}", runtime.config.node_hostname(name));
            let mut up = vec!["up"];
            up.extend(node_flags(&hostname));
            if let Err(error) = cli(settings, socket, &up).await {
                let error = crate::api::secrets::scrub(&error);
                return format!("the route's node is stopped and could not be started: {error}");
            }
        }
        "the route's node was stopped; it is starting again".to_string()
    }

    /// Signs in with the route's auth key, or with one made for this sign-in alone.
    async fn sign_in_now(
        &self,
        settings: &WorkerConfig,
        dir: &Path,
        socket: &Path,
        name: &str,
        route: &RouteConfig,
        again: &mut Duration,
    ) -> Result<(), String> {
        if route.tag.is_empty() {
            let key = self.auth_key(route).await?;
            return self
                .sign_in_with(settings, dir, socket, name, route, key)
                .await;
        }
        let made = self.make_key(name, &route.tag, again).await?;
        let outcome = match made.check(&route.tag) {
            Ok(()) => {
                let key = made.value.expose().to_string();
                self.sign_in_with(settings, dir, socket, name, route, key)
                    .await
            }
            Err(reason) => Err(reason),
        };
        // Past the CLI's time, the node may still be signing in with the key.
        if let Err(reason) = &outcome
            && !reason.ends_with(CLI_TIMED_OUT)
        {
            self.discard_key(name, made.id());
        }
        outcome
    }

    /// The key reaches the CLI as a file readable by this user only, removed as this ends, cut
    /// short or not.
    async fn sign_in_with(
        &self,
        settings: &WorkerConfig,
        dir: &Path,
        socket: &Path,
        name: &str,
        route: &RouteConfig,
        key: String,
    ) -> Result<(), String> {
        let path = dir.join(KEY_FILE);
        // The write owns the file's removal: cut short here, it may still finish.
        let key_file = blocking(move || {
            let file = KeyFile(path);
            write_private(&file.0, &key).map(|()| file)
        })
        .await?
        .map_err(|error| format!("the route's key file: {error}"))?;
        let hostname = format!("--hostname={}", route.node_hostname(name));
        let key = format!("--auth-key=file:{}", key_file.0.display());
        let mut up = vec!["up", key.as_str()];
        up.extend(node_flags(&hostname));
        let result = cli(settings, socket, &up).await;
        drop(key_file);
        result.map(|_| ()).map_err(|error| {
            format!(
                "the route's node could not sign in: {}",
                crate::api::secrets::scrub(&error)
            )
        })
    }

    fn emit_change(&self, state: RouteState) {
        // A route can return to the same state twice in one second, even across a restart.
        (self.emit)(RouteChanged {
            event_id: uuid::Uuid::new_v4().to_string(),
            state,
        });
    }

    fn publish(
        &self,
        name: &str,
        route: &RouteConfig,
        exit_node: Option<ExitNodeState>,
        up: bool,
        reason: Option<String>,
        hint: Hint<'_>,
    ) {
        let exit_node = exit_node.unwrap_or_else(|| ExitNodeState {
            name: route.exit_nodes[0].clone(),
            online: false,
            in_use: false,
        });
        // A pass opens the gate itself, checked against the bus (`Gate::open_if`); here it only
        // ever closes.
        if !up && let Some(behind) = self.gates.lock().unwrap().get(name) {
            behind.gate.shut();
        }
        let daemon = self.daemons.lock().unwrap().contains(name);
        // The HTTP proxy may have forced a restart after we read the daemon.
        let exit_nodes = listed_exit_nodes(route, hint.status.filter(|_| daemon));
        let mut states = self.states.write().unwrap();
        // The gate closed after the last pass and opens again in this one: whatever went through
        // the route was cut, so that is published before the route is up again.
        if up
            && hint.closed
            && let Some(state) = states.get_mut(name).filter(|state| state.up)
        {
            state.went_down();
            state.reason = Some(GATE_CLOSED.to_string());
            state.cause = Cause::ExitNodeDown;
            self.emit_change(state.clone());
        }
        let previous = states.get(name);
        let since = match previous {
            Some(p) if p.up == up => p.since,
            _ => now_unix(),
        };
        let order = |node: &str| route.exit_nodes.iter().position(|n| n == node);
        let cause = match previous {
            None => Cause::Started,
            Some(p) if p.exit_node.name != exit_node.name => {
                if hint.outside {
                    Cause::Outside
                } else if hint.by_hand {
                    Cause::ByHand
                } else if order(&exit_node.name) < order(&p.exit_node.name) {
                    Cause::SwitchedBack
                } else {
                    Cause::SwitchedOver
                }
            }
            Some(p) if p.up && !up => {
                if hint.probe_failed {
                    Cause::ProbeFailed
                } else if hint.outside {
                    Cause::Outside
                } else {
                    Cause::ExitNodeDown
                }
            }
            Some(p) if !p.up && up => Cause::ExitNodeBack,
            Some(_) if hint.outside => Cause::Outside,
            Some(p) => p.cause,
        };
        let next = RouteState {
            route: name.to_string(),
            up,
            daemon,
            // A confined route's daemon runs in no other way.
            confined: daemon && route.confined,
            reason,
            proxy: proxy_url(route.socks5_port),
            http_proxy: (route.http_port != 0)
                .then(|| format!("http://127.0.0.1:{}", route.http_port)),
            listening: self.listening(name, route),
            exit_node,
            exit_nodes,
            cause,
            since,
        };
        if previous == Some(&next) {
            return;
        }
        states.insert(name.to_string(), next.clone());
        drop(states);
        self.emit_change(next);
    }

    /// Leave to pass the route's gate, while it is open and the route runs with `config`: it
    /// holds for as long as the route stays up as it is.
    pub(super) fn admission(&self, route: &str, config: &RouteConfig) -> Option<gate::Admission> {
        let gates = self.gates.lock().unwrap();
        let behind = gates.get(route).filter(|behind| &behind.config == config)?;
        behind.gate.admit()
    }

    /// What the route's own daemon sees of its tailnet now; `Err` says why it cannot tell.
    pub(super) async fn seen_by(&self, route: &str) -> Result<Status, String> {
        if !self.daemons.lock().unwrap().contains(route) {
            return Err("the route's node does not run".to_string());
        }
        let settings = self.settings();
        let socket = settings
            .egress
            .state_root()
            .join(route)
            .join("tailscaled.sock");
        // `status` exits non-zero while the node is not signed in; its JSON may still say so.
        let answer = cli(&settings, &socket, &["status", "--json"]).await;
        let (Ok(text) | Err(text)) = &answer;
        let status = serde_json::from_str::<Value>(text)
            .map(|value| parse_status(&value))
            .map_err(|_| match &answer {
                Err(error) if !error.is_empty() => error.chars().take(200).collect::<String>(),
                _ => "the route's daemon does not answer".to_string(),
            })?;
        if status.backend_state != "Running" {
            return Err("the route's node is not connected to its tailnet".to_string());
        }
        Ok(status)
    }

    /// The public endpoints the route's own daemon shows for `exit`, the exit node it must be
    /// using now ([`exit_address::exit_endpoints`]).
    pub(super) async fn exit_endpoints(
        &self,
        route: &str,
        exit: &str,
    ) -> Result<Vec<std::net::IpAddr>, String> {
        let settings = self.settings();
        let socket = settings
            .egress
            .state_root()
            .join(route)
            .join("tailscaled.sock");
        let text = cli(&settings, &socket, &["status", "--json"])
            .await
            .map_err(|error| error.chars().take(200).collect::<String>())?;
        let raw = serde_json::from_str::<Value>(&text)
            .map_err(|error| format!("its status is not JSON: {error}"))?;
        let status = parse_status(&raw);
        if status.backend_state != "Running"
            || status.peers.iter().filter(|p| p.in_use).count() != 1
            || !decide::find_peer(&status, exit)
                .is_some_and(|p| p.online && p.exit_option && p.in_use)
        {
            return Err("it does not use that exit node now".to_string());
        }
        // Without the map, only the connection's own address can prove the exit.
        let netmap = cli(&settings, &socket, &["debug", "netmap"])
            .await
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        Ok(exit_address::exit_endpoints(&raw, netmap.as_ref()))
    }

    /// A client that sends everything through the route's gate.
    pub fn client_for(&self, port: u16) -> Result<reqwest::Client, String> {
        let mut cached = self.http.lock().unwrap();
        if let Some((p, client)) = cached.as_ref()
            && *p == port
        {
            return Ok(client.clone());
        }
        let client = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(proxy_url(port)).map_err(|e| format!("api_error: {e}"))?)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(functions::check_timeout())
            .build()
            .map_err(|e| format!("api_error: {e}"))?;
        *cached = Some((port, client.clone()));
        Ok(client)
    }
}

/// Ends the error of a CLI call that `command_timeout_ms` cut short.
const CLI_TIMED_OUT: &str = "the Tailscale CLI timed out";

/// Runs the CLI against one route's daemon. `Err` carries what it printed.
async fn cli(settings: &WorkerConfig, socket: &Path, args: &[&str]) -> Result<String, String> {
    let output = tokio::time::timeout(
        Duration::from_millis(settings.command_timeout_ms),
        Command::new(&settings.tailscale_binary)
            .arg(format!("--socket={}", socket.display()))
            .args(args)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| CLI_TIMED_OUT.to_string())?
    .map_err(|error| format!("could not run the Tailscale CLI: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    if output.status.success() {
        Ok(stdout)
    } else if !stdout.trim().is_empty() {
        Err(stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// The auth key's file in a route's state folder, while its node signs in.
const KEY_FILE: &str = "auth-key";

/// A [`KEY_FILE`], removed when dropped.
struct KeyFile(PathBuf);

impl Drop for KeyFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Runs `work`, which waits on files or other programs, off the runtime's threads: one held up
/// there could keep the stop signals and every timer from being seen.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| format!("a pass's file work failed: {error}"))
}

/// What `up` is told of a route's node. Every setting it does not name goes back to its default, as
/// `up` requires once the worker has set the exit node; the next pass sets that again.
fn node_flags(hostname: &str) -> [&str; 5] {
    [
        "--reset",
        hostname,
        "--accept-dns=true",
        "--accept-routes=false",
        "--shields-up",
    ]
}

/// How long a stopped node of a confined route has to start before it is told to again.
const RESTART_NODE: Duration = Duration::from_secs(60);

/// There while the tailnet has required logs of a confined route's node and the node has not run
/// without that since. A node found stopped meanwhile was stopped by that; any other by somebody.
const LOGS_REQUIRED: &str = "logs-required";

/// Keeps [`LOGS_REQUIRED`] in the route's folder as its node reports, and says whether it is there.
fn note_logs(dir: &Path, required: bool, running: bool) -> bool {
    let file = dir.join(LOGS_REQUIRED);
    if required {
        if !file.exists()
            && let Err(error) = std::fs::write(&file, "")
        {
            tracing::warn!(%error, "a route's folder cannot be written");
        }
        return true;
    }
    if running {
        let _ = std::fs::remove_file(&file);
    }
    file.exists()
}

/// Why a confined route stays down on such a tailnet.
const NEEDS_LOGS: &str = "the tailnet requires its nodes to send logs (network flow logs), which a confined route's node cannot: switch them off for this tailnet";

/// The daemon's own log, in the route's folder, and the part of it kept when it grew too long.
const LOG: &str = "tailscaled.log";
const OLDER_LOG: &str = "tailscaled.log.old";
/// How long [`LOG`] may grow, in bytes.
const LOG_MOST: u64 = 10 * 1024 * 1024;

/// Moves the daemon's log aside once it is too long, over what was moved before. The daemon goes on
/// writing to the same file, at its end wherever that is.
fn trim_log(dir: &Path) -> std::io::Result<()> {
    let log = dir.join(LOG);
    if std::fs::metadata(&log)?.len() <= LOG_MOST {
        return Ok(());
    }
    std::fs::copy(&log, dir.join(OLDER_LOG))?;
    std::fs::OpenOptions::new()
        .write(true)
        .open(&log)?
        .set_len(0)
}

/// Whether a Unix socket can have this path: the system takes about a hundred bytes.
fn socket_path_fits(path: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::net::SocketAddr::from_pathname(path).is_ok();
    #[cfg(not(unix))]
    return path.file_name().is_some();
}

fn backoff(failures: u32) -> Duration {
    Duration::from_secs((1u64 << failures.min(6)).min(60))
}

fn free_port() -> std::io::Result<u16> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port())
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn write_private(path: &Path, value: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(value.as_bytes())
}
