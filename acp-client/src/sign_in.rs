//! An agent's own sign-in, run for the app: one at a time per agent, as a
//! task that publishes its state through a `watch` channel, and what its
//! command prints in a terminal through a second one. Its process is the
//! only one told that links can be shown and given the display.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use base64::Engine;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch};
use tokio::time::timeout;

use crate::builtin::{iii_cli_env, missing_adapter};
use crate::cache::AgentCache;
use crate::checked::Checked;
use crate::config::AgentEntry;
use crate::elicitation;
use crate::key::Key;
use crate::manager::{AgentRow, Manager, STOPPING};
use crate::permission::single_line;
use crate::probe::{self, Failure};
use crate::process::{self, AgentProcess, DISPLAY_ENV, SpawnError, SpawnSpec};
use crate::rpc::{Inbound, RpcError};
use crate::terminal::Screen;
#[cfg(unix)]
use crate::terminal::Terminal;
use crate::wire::{self, Wire};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Starting,
    Choose,
    Waiting,
    /// The method's own command runs in a terminal.
    Terminal,
    Checking,
    Done,
    Failed,
    Cancelled,
}

impl Phase {
    fn ended(self) -> bool {
        matches!(self, Phase::Done | Phase::Failed | Phase::Cancelled)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Method {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Set for a `terminal` method.
    #[serde(skip)]
    pub login: Option<Login>,
}

/// A method's own command line and environment, added to the entry's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Login {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// What the agent wrote, under the key the SDK masks in traces.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct Secret {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// What the command printed, base64; only `status` gives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// Where `output` starts in all the command printed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_start: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SignInState {
    pub id: String,
    /// The key of the agent's entry.
    pub agent: String,
    pub state: Phase,
    /// 1 at the start, one more per change.
    pub version: u64,
    /// Only in `choose`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub methods: Vec<Method>,
    /// Only in `waiting`: a browser page cannot open on the worker's computer.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_display: bool,
    /// Only in `waiting` and `terminal`: the agent offered more than one way.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub other_ways: bool,
    /// The terminal's size, from `terminal` to the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    /// The window that sets the terminal's size and answers its program's
    /// queries: the last one that a `start`, `choose` or `input` named.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// In `waiting` and `failed`, and any output `status` was asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret: Option<Secret>,
}

pub struct SignInTimings {
    /// The whole sign-in, from its start.
    pub whole: Duration,
    /// How long an ended one stays readable.
    pub kept: Duration,
    /// How long `status` waits for something newer.
    pub status_wait: Duration,
    /// How often a command that is still open is asked, by a probe of its
    /// agent, whether it signed in.
    pub ready_every: Duration,
}

impl Default for SignInTimings {
    fn default() -> Self {
        SignInTimings {
            whole: Duration::from_secs(15 * 60),
            kept: Duration::from_secs(60),
            status_wait: Duration::from_secs(25),
            ready_every: Duration::from_secs(5),
        }
    }
}

/// The text of a call that names a sign-in that is gone; the app looks for it.
pub const OVER: &str = "This sign-in is over. Start a new one.";

const MAX_TEXT_CHARS: usize = 300;
/// A link's message: well above a device-code text, still a bound.
const MAX_MESSAGE_CHARS: usize = 2_000;
const NO_METHOD: &str = "The agent has no such sign-in method.";
const CHANGED: &str = "The agent's settings changed. Start again.";
const GONE: &str = "The agent was removed or turned off.";
const NOT_ACP: &str = "The agent wrote output that is not ACP.";
const STOPPED: &str = "acp-client stopped.";
const NO_TERMINAL: &str = "This sign-in has no terminal open.";
const TOO_MUCH: &str = "That is too much to send at once.";
const UNREAD: &str = "The command has not read what was typed before.";
const NOT_AN_OWNER: &str = "An owner is 1 to 64 bytes.";
const MAX_OWNER_BYTES: usize = 64;
/// The most one `input` carries, in bytes.
const MAX_INPUT_BYTES: usize = 65_536;
/// The most typed bytes that wait for the command to read them.
const MAX_WAITING: usize = 1024 * 1024;

/// The terminal's size until the app says.
#[cfg(unix)]
const COLS: u16 = 80;
#[cfg(unix)]
const ROWS: u16 = 24;
#[cfg(unix)]
const MAX_COLS: u16 = 500;
#[cfg(unix)]
const MAX_ROWS: u16 = 300;
#[cfg(unix)]
const PUBLISH_EVERY: Duration = Duration::from_millis(50);
#[cfg(unix)]
const DRAIN: Duration = Duration::from_secs(1);
#[cfg(unix)]
const REPAINT_AFTER: Duration = Duration::from_millis(50);

/// How a sign-in ends from outside its work.
type End = (Phase, Option<&'static str>);

/// One `input`.
#[cfg_attr(not(unix), allow(dead_code))]
struct Input {
    /// What was typed, with its part of `MAX_WAITING`.
    typed: Option<(String, OwnedSemaphorePermit)>,
    /// Columns and rows.
    size: Option<(u16, u16)>,
}

struct Record {
    agent: String,
    /// Of the entry it started with.
    fingerprint: String,
    state: watch::Receiver<SignInState>,
    /// Weak: the state closes with its task.
    tx: Weak<watch::Sender<SignInState>>,
    screen: watch::Receiver<Screen>,
    end: mpsc::UnboundedSender<End>,
    input: mpsc::UnboundedSender<Input>,
    /// What typed bytes may still wait, of `MAX_WAITING`.
    waiting: Arc<Semaphore>,
    /// Taken by the first valid `choose`.
    choice: Option<oneshot::Sender<String>>,
}

/// The task's ends of the terminal's channels.
#[cfg_attr(not(unix), allow(dead_code))]
struct Pty {
    screen: watch::Sender<Screen>,
    typed: mpsc::UnboundedReceiver<Input>,
}

/// What the work started, which its task stops at every end.
#[derive(Default)]
struct Held {
    agent: Option<AgentProcess>,
    /// With the task that moves what it prints to the screen.
    #[cfg(unix)]
    terminal: Option<(Terminal, tokio::task::JoinHandle<()>)>,
    /// The working folder of both.
    tmp: Option<TempDir>,
    /// The login may have gone out, or the command run, and its answer is not in.
    unanswered: bool,
    /// The stop of a command whose agent is ready, which every end waits for.
    #[cfg(unix)]
    stopping: Option<tokio::task::JoinHandle<()>>,
}

/// The sign-ins by id, and how many sign-ins each agent saw end in a probe.
#[derive(Default)]
pub(crate) struct SignIns {
    records: Mutex<HashMap<String, Record>>,
    counts: Mutex<HashMap<String, u64>>,
    /// The agents a sign-out runs for; changed only under `records`.
    signing_out: Mutex<HashSet<String>>,
}

/// Marks a running sign-out until dropped.
struct SigningOut<'a>(&'a SignIns, String);

impl Drop for SigningOut<'_> {
    fn drop(&mut self) {
        let _records = self.0.records();
        self.0.signing_out().remove(&self.1);
    }
}

impl SignIns {
    fn records(&self) -> std::sync::MutexGuard<'_, HashMap<String, Record>> {
        self.records.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn signing_out(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.signing_out.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Marks a sign-out of `key`, unless a sign-in of it runs.
    fn sign_out(&self, key: &str) -> Option<SigningOut<'_>> {
        let records = self.records();
        if records
            .values()
            .any(|r| r.agent == key && !r.state.borrow().state.ended())
        {
            return None;
        }
        self.signing_out().insert(key.to_string());
        Some(SigningOut(self, key.to_string()))
    }

    fn raise(&self, key: &str) {
        let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        *counts.entry(key.to_string()).or_default() += 1;
    }

    fn watch(
        &self,
        id: &str,
    ) -> Result<(watch::Receiver<SignInState>, watch::Receiver<Screen>), String> {
        let records = self.records();
        let record = records.get(id).ok_or(OVER)?;
        Ok((record.state.clone(), record.screen.clone()))
    }

    /// Ends the running sign-ins of `key`, or of every agent, but those the
    /// entry of fingerprint `keep` started, and gives their states.
    pub(crate) fn end(
        &self,
        key: Option<&str>,
        keep: Option<&str>,
        end: End,
    ) -> Vec<watch::Receiver<SignInState>> {
        let records = self.records();
        records
            .values()
            .filter(|r| key.is_none_or(|k| r.agent == k))
            .filter(|r| keep.is_none_or(|f| r.fingerprint != f))
            .filter(|r| !r.state.borrow().state.ended())
            .map(|r| {
                let _ = r.end.send(end);
                r.state.clone()
            })
            .collect()
    }
}

fn check_owner(owner: &Option<String>) -> Result<(), String> {
    let fits = |o: &String| (1..=MAX_OWNER_BYTES).contains(&o.len());
    let all = owner.as_ref().is_none_or(fits);
    all.then_some(()).ok_or(NOT_AN_OWNER.into())
}

impl Record {
    /// Gives the terminal, open or to come, to the window `owner`.
    fn give(&self, owner: Option<String>) {
        let (Some(owner), Some(tx)) = (owner, self.tx.upgrade()) else {
            return;
        };
        tx.send_if_modified(|s| {
            let new = !s.state.ended() && s.owner.as_ref() != Some(&owner);
            if new {
                s.owner = Some(owner);
                s.version += 1;
            }
            new
        });
    }
}

/// The state once it ended; one whose task is gone is as it was left.
async fn ended(mut state: watch::Receiver<SignInState>) -> SignInState {
    let _ = state.wait_for(|s| s.state.ended()).await;
    state.borrow().clone()
}

/// Moves to `phase` with only the fields `fill` sets; the terminal's size stays.
fn to(tx: &watch::Sender<SignInState>, phase: Phase, fill: impl FnOnce(&mut SignInState)) {
    tx.send_modify(|s| {
        s.state = phase;
        s.version += 1;
        s.methods.clear();
        s.no_display = false;
        s.other_ways = false;
        s.secret = None;
        fill(s);
    });
}

impl Manager {
    /// Starts a sign-in of `key`, or gives the one that runs for it. Its
    /// terminal is the window `owner`'s from now on.
    pub async fn sign_in_start(
        self: &Arc<Self>,
        key: &str,
        owner: Option<String>,
    ) -> Result<SignInState, String> {
        let _using = self.installs.using(key).await;
        check_owner(&owner)?;
        let mut records = self.sign_ins.records();
        // Under the lock `shutdown` ends them all with.
        if self.is_closing() {
            return Err(STOPPING.into());
        }
        // Under it too: an apply that changes the entry after this ends what it finds.
        let (entry, _) = self.snapshot(key)?;
        // Found without its adapter: there is nothing to start.
        if let Some(missing) = missing_adapter(self.options.builtins, &entry) {
            return Err(missing.into());
        }
        if let Some(running) = records
            .values()
            .find(|r| r.agent == key && !r.state.borrow().state.ended())
        {
            running.give(owner);
            return Ok(running.state.borrow().clone());
        }
        if self.sign_ins.signing_out().contains(key) {
            return Err(format!(
                "{} is signing out. Try again in a moment.",
                entry.name
            ));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let (tx, rx) = watch::channel(SignInState {
            id: id.clone(),
            agent: key.to_string(),
            state: Phase::Starting,
            version: 1,
            methods: vec![],
            no_display: false,
            other_ways: false,
            cols: None,
            rows: None,
            owner,
            secret: None,
        });
        let tx = Arc::new(tx);
        let (screen_tx, screen) = watch::channel(Screen::default());
        let (end, ends) = mpsc::unbounded_channel();
        let (input, typed) = mpsc::unbounded_channel();
        let (choice, chosen) = oneshot::channel();
        let first = rx.borrow().clone();
        records.insert(
            id.clone(),
            Record {
                agent: key.to_string(),
                fingerprint: entry.fingerprint(),
                state: rx,
                tx: Arc::downgrade(&tx),
                screen,
                end,
                input,
                waiting: Arc::new(Semaphore::new(MAX_WAITING)),
                choice: Some(choice),
            },
        );
        drop(records);
        let pty = Pty {
            screen: screen_tx,
            typed,
        };
        let work = run(self.clone(), entry, id, tx, pty, ends, chosen);
        tokio::spawn(async move {
            let _guard = _using;
            work.await;
        });
        Ok(first)
    }

    /// Picks the method of a sign-in in `choose`; gives its state after that.
    /// Its terminal is the window `owner`'s from now on.
    pub async fn sign_in_choose(
        &self,
        id: &str,
        method: &str,
        owner: Option<String>,
    ) -> Result<SignInState, String> {
        check_owner(&owner)?;
        let mut state = {
            let mut records = self.sign_ins.records();
            let record = records.get_mut(id).ok_or(OVER)?;
            let current = record.state.borrow().clone();
            if current.state == Phase::Choose {
                if !current.methods.iter().any(|m| m.id == method) {
                    return Err(NO_METHOD.into());
                }
                if let Some(choice) = record.choice.take() {
                    let _ = choice.send(method.to_string());
                }
            }
            record.give(owner);
            record.state.clone()
        };
        let _ = state.wait_for(|s| s.state != Phase::Choose).await;
        let state = state.borrow().clone();
        Ok(state)
    }

    /// The state once it is newer than `version`, or once the command
    /// printed after `output_offset`, or after `status_wait`. With an
    /// `output_offset`, what was printed after it comes along.
    pub async fn sign_in_status(
        &self,
        id: &str,
        version: u64,
        output_offset: Option<u64>,
    ) -> Result<SignInState, String> {
        let (mut state, mut screen) = self.sign_ins.watch(id)?;
        let unread = |screen: &Screen| output_offset.is_some_and(|o| screen.since(o).is_some());
        let wait = async {
            let mut printing = true;
            loop {
                if state.borrow_and_update().version > version
                    || unread(&screen.borrow_and_update())
                {
                    return;
                }
                tokio::select! {
                    changed = state.changed() => if changed.is_err() {
                        return;
                    },
                    // Closed: nothing new, else every window would ask in a tight loop.
                    changed = screen.changed(), if printing => printing = changed.is_ok(),
                }
            }
        };
        let _ = timeout(self.options.sign_in.status_wait, wait).await;
        let mut answer = state.borrow().clone();
        if let Some((start, bytes)) = output_offset.and_then(|o| screen.borrow().since(o)) {
            let secret = answer.secret.get_or_insert_with(Secret::default);
            secret.output = Some(base64::engine::general_purpose::STANDARD.encode(bytes));
            secret.output_start = Some(start);
        }
        Ok(answer)
    }

    /// Types `data` into the sign-in's terminal, sets its size (columns,
    /// rows) and gives it to the window `owner`; gives its state as it was.
    pub async fn sign_in_input(
        &self,
        id: &str,
        data: Option<String>,
        size: Option<(u16, u16)>,
        owner: Option<String>,
    ) -> Result<SignInState, String> {
        let records = self.sign_ins.records();
        let record = records.get(id).ok_or(OVER)?;
        let state = record.state.borrow().clone();
        if state.state.ended() {
            return Err(OVER.into());
        }
        if state.state != Phase::Terminal {
            return Err(NO_TERMINAL.into());
        }
        if data.as_ref().is_some_and(|d| d.len() > MAX_INPUT_BYTES) {
            return Err(TOO_MUCH.into());
        }
        check_owner(&owner)?;
        let typed = match data.filter(|d| !d.is_empty()) {
            Some(data) => {
                let waiting = record.waiting.clone();
                // At most MAX_INPUT_BYTES, which fits.
                let permit = waiting.try_acquire_many_owned(data.len() as u32);
                Some((data, permit.map_err(|_| UNREAD)?))
            }
            None => None,
        };
        // Closed once the command stopped.
        record
            .input
            .send(Input { typed, size })
            .map_err(|_| NO_TERMINAL)?;
        // Now, not as the command's loop gets to it: a later window's claim would be undone.
        record.give(owner);
        Ok(state)
    }

    /// Ends the sign-in and answers once it ended; one that ended already is given as it is.
    pub async fn sign_in_cancel(&self, id: &str) -> Result<SignInState, String> {
        let state = {
            let records = self.sign_ins.records();
            let record = records.get(id).ok_or(OVER)?;
            let _ = record.end.send((Phase::Cancelled, None));
            record.state.clone()
        };
        Ok(ended(state).await)
    }

    /// How many sign-ins and sign-outs of `key` this worker saw end in a probe.
    pub fn sign_in_count(&self, key: &str) -> u64 {
        let counts = self
            .sign_ins
            .counts
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        counts.get(key).copied().unwrap_or(0)
    }

    /// Ends the running sign-ins of an agent an apply removed, or changed
    /// to the entry of fingerprint `now`: one that entry started runs on.
    pub(crate) fn end_sign_ins(&self, key: &str, now: Option<&str>) {
        let why = if now.is_some() { CHANGED } else { GONE };
        self.sign_ins
            .end(Some(key), now, (Phase::Failed, Some(why)));
    }

    /// Ends every sign-in and waits until each ended: one past `checking`
    /// leaves the stop of its process to its own task.
    pub(crate) async fn end_all_sign_ins(&self) {
        for state in self
            .sign_ins
            .end(None, None, (Phase::Failed, Some(STOPPED)))
        {
            ended(state).await;
        }
    }
}

/// The sign-in's task: its work, until it ends, a cancel, or the time is
/// up. In `checking` the agent signed in: only the probe's verdict, or a
/// settings change, a removed entry or a stopping worker, ends it.
async fn run(
    manager: Arc<Manager>,
    entry: AgentEntry,
    id: String,
    tx: Arc<watch::Sender<SignInState>>,
    mut pty: Pty,
    mut ends: mpsc::UnboundedReceiver<End>,
    chosen: oneshot::Receiver<String>,
) {
    let timings = &manager.options.sign_in;
    let grace = manager.options.probe.stop_grace;
    let mut held = Held::default();
    let (phase, why) = {
        let work = work(&manager, &entry, &tx, &mut pty, &mut held, chosen);
        tokio::pin!(work);
        let late = tokio::time::sleep(timings.whole);
        tokio::pin!(late);
        let mut late_in_check = false;
        let checking = || tx.borrow().state == Phase::Checking;
        loop {
            tokio::select! {
                done = &mut work => break match done {
                    Ok(()) => (Phase::Done, None),
                    Err(why) => (Phase::Failed, Some(why)),
                },
                Some((phase, why)) = ends.recv() => {
                    if phase != Phase::Cancelled || !checking() {
                        break (phase, why.map(str::to_string));
                    }
                }
                _ = &mut late, if !late_in_check => {
                    if !checking() {
                        let took = format!("The sign-in took longer than {}.", span(timings.whole));
                        break (Phase::Failed, Some(took));
                    }
                    late_in_check = true;
                }
            }
        }
    };
    // The login went out, or the command ran, and got no answer: it may have
    // worked. Before the stop: a turn that starts meanwhile must not reuse a
    // process from before.
    if held.unanswered {
        manager.sign_ins.raise(&entry.key);
    }
    // What comes now would never be typed: refuse it.
    pty.typed.close();
    #[cfg(unix)]
    if let Some((terminal, mut printer)) = held.terminal.take() {
        terminal.stop(grace).await;
        drain(&mut printer).await;
    }
    #[cfg(unix)]
    if let Some(stopping) = held.stopping.take() {
        let _ = stopping.await;
    }
    if let Some(agent) = held.agent.take() {
        agent.stop(grace).await;
    }
    // After the stop: the agent may still write in it.
    drop(held.tmp.take());
    // Not awaited: a cancel answers once the agent stopped.
    if held.unanswered {
        let (manager, key) = (manager.clone(), entry.key.clone());
        tokio::spawn(async move { manager.probe(&key).await });
    }
    tracing::info!(agent = %entry.key, outcome = ?phase, "the sign-in ended");
    to(&tx, phase, |s| {
        s.secret = why.map(|why| Secret {
            message: Some(single_line(&why, MAX_TEXT_CHARS)),
            ..Secret::default()
        });
    });
    // With the screen's: `status` takes a closed one as nothing new.
    drop((tx, pty));
    let kept = timings.kept;
    // Let the strong one go: a shadow would hold the manager for `kept`.
    let manager = {
        let weak = Arc::downgrade(&manager);
        drop(manager);
        weak
    };
    tokio::time::sleep(kept).await;
    if let Some(manager) = manager.upgrade() {
        manager.sign_ins.records().remove(&id);
    }
}

/// `whole` as the failure says it.
fn span(whole: Duration) -> String {
    let (n, unit) = match whole.as_secs() {
        s if s >= 60 && s % 60 == 0 => (s / 60, "minute"),
        s => (s, "second"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// From the start to the probe's verdict; `held` keeps what it started.
async fn work(
    manager: &Arc<Manager>,
    entry: &AgentEntry,
    tx: &watch::Sender<SignInState>,
    #[cfg_attr(not(unix), allow(unused_variables))] pty: &mut Pty,
    held: &mut Held,
    chosen: oneshot::Receiver<String>,
) -> Result<(), String> {
    let key = &entry.key;
    let grace = manager.options.probe.stop_grace;
    // First: nobody should sign in for a key that then has no place.
    if let Some(kept) = entry.kept_key() {
        kept.can_keep(manager.host().as_ref(), &entry.name).await?;
    }
    let folder =
        probe::temp_folder().map_err(|e| format!("Could not make a temporary folder: {e}"))?;
    let tmp_path = held.tmp.insert(folder).path().to_path_buf();
    let (init, inbound) = start(manager, entry, &tmp_path, true, &mut held.agent).await?;
    let offered =
        crate::cache::field(&init, "authMethods", "auth_methods").and_then(Value::as_array);
    let known: Vec<String> = manager
        .cache(key)
        .await
        .map(|c| c.auth_methods.iter().filter_map(method_id).collect())
        .unwrap_or_default();
    let methods = usable(offered.map_or(&[][..], Vec::as_slice), &known);
    let method = match &methods[..] {
        [] => {
            let detail = manager.cache(key).await.and_then(|c| c.detail);
            let text = "This agent has no sign-in that works from here.";
            return Err(detail.map_or(text.to_string(), |d| format!("{text} {d}")));
        }
        [one] => one.clone(),
        _ => {
            to(tx, Phase::Choose, |s| s.methods = methods.clone());
            // Its sender lives as long as the record, which outlives this task.
            let id = chosen.await.map_err(|_| OVER.to_string())?;
            let chosen = methods.iter().find(|m| m.id == id);
            chosen.cloned().ok_or(NO_METHOD.to_string())?
        }
    };
    let other_ways = methods.len() > 1;
    // An exit without an answer may follow a sign-in: the probe tells.
    let exited = match &method.login {
        #[cfg(unix)]
        Some(login) => {
            tracing::info!(agent = %key, method = %method.id, "the sign-in runs the agent's command");
            by_command(manager, entry, login, tx, pty, held, other_ways).await?;
            None
        }
        _ => {
            tracing::info!(agent = %key, method = %method.id, "the sign-in asks the agent to sign in");
            match by_link(entry, tx, &method.id, other_ways, inbound, held, grace).await? {
                Answered::Exited(why) => Some(why),
                Answered::Yes(answer) => {
                    keep_key(manager, entry, tx, &answer, held).await?;
                    None
                }
            }
        }
    };

    // From here the task below counts and probes.
    held.unanswered = false;
    // A command stopped for its ready agent is checking already.
    if tx.borrow().state != Phase::Checking {
        to(tx, Phase::Checking, |_| {});
    }
    // On a task of its own: an end from outside here must not lose the count or what the probe finds.
    let (done, folder) = (held.agent.take(), held.tmp.take());
    let (manager, key) = (manager.clone(), key.clone());
    let row = tokio::spawn(async move {
        // Before the stop: a turn that starts meanwhile must not reuse a process from before.
        manager.sign_ins.raise(&key);
        if let Some(done) = done {
            done.stop(grace).await;
        }
        drop(folder);
        manager.probe(&key).await
    })
    .await
    .map_err(|_| GONE.to_string())?
    .map_err(|e| if e == STOPPING { STOPPED } else { GONE }.to_string())?;
    match (row.state.as_str(), exited) {
        ("ready", _) => Ok(()),
        (_, Some(exited)) => Err(exited),
        ("sign_in", None) => Err("The agent still asks for a sign-in.".into()),
        _ => Err(row
            .detail
            .unwrap_or_else(|| format!("The agent is {}.", row.state))),
    }
}

/// Keeps the key in the agent's `answer`, for one whose key iii keeps. It is
/// kept before the count: a process that starts after the count has it.
async fn keep_key(
    manager: &Manager,
    entry: &AgentEntry,
    tx: &watch::Sender<SignInState>,
    answer: &Value,
    held: &mut Held,
) -> Result<(), String> {
    let Some(kept) = entry.kept_key() else {
        return Ok(());
    };
    let maker = kept.maker;
    let Some(key) = Key::of_answer(answer) else {
        held.unanswered = false;
        return Err(format!("{maker} gave no key, so you aren't signed in."));
    };
    // The person is through: neither a cancel nor the time limit ends it now.
    to(tx, Phase::Checking, |_| {});
    // A failed write leaves `unanswered`: it may have come through.
    let done = kept.keep(manager.host().as_ref(), &key).await;
    done.map_err(|why| {
        let valid = kept.still_valid();
        format!("{maker} signed you in, but iii couldn't keep the key, so you aren't signed in here. {why} {valid}")
    })
}

/// How an agent took a sign-in.
enum Answered {
    Yes(Value),
    /// It exited without an answer: why.
    Exited(String),
}

/// Asks the agent to sign in with `method` and shows the link it sends,
/// until it answers.
async fn by_link(
    entry: &AgentEntry,
    tx: &watch::Sender<SignInState>,
    method: &str,
    other_ways: bool,
    mut inbound: mpsc::UnboundedReceiver<Inbound>,
    held: &mut Held,
    grace: Duration,
) -> Result<Answered, String> {
    let no_display = cfg!(target_os = "linux") && !has_display(entry);
    to(tx, Phase::Waiting, |s| {
        s.no_display = no_display;
        s.other_ways = other_ways;
    });
    let process = held.agent.as_mut().expect("the process started");
    let login = match process.rpc.wire() {
        Wire::V1 => "authenticate",
        Wire::V2 => "auth/login",
    };
    let dropped = process.rpc.dropped_frames();
    let rpc = &process.rpc;
    held.unanswered = true;
    // In a block: the request borrows the process, which a failure below reads.
    let answer = {
        let answer = rpc.request(login, json!({"methodId": method}));
        tokio::pin!(answer);
        let mut ticks = tokio::time::interval(Duration::from_millis(200));
        let mut open = true;
        loop {
            tokio::select! {
                // Polled first: its first poll sends the login, which `unanswered` already counts.
                biased;
                answer = &mut answer => break answer,
                message = inbound.recv(), if open => match message {
                    Some(Inbound::Request { id, method, params })
                        if method == elicitation::METHOD && params["mode"] == "url" =>
                    {
                        let url = params["url"].as_str().unwrap_or_default();
                        if !is_web(url) {
                            let _ = rpc.respond(id, Ok(elicitation::decline()));
                            return Err("The agent sent a link that is not a web address.".into());
                        }
                        let text = params["message"].as_str();
                        to(tx, Phase::Waiting, |s| {
                            s.no_display = no_display;
                            s.other_ways = other_ways;
                            s.secret = Some(Secret {
                                url: Some(url.to_string()),
                                code: text.and_then(code),
                                message: text.map(|m| single_line(m, MAX_MESSAGE_CHARS)),
                                ..Secret::default()
                            });
                        });
                        // After the state: the agent may wait for this before it listens.
                        let _ = rpc.respond(id, Ok(json!({"action": "accept"})));
                    }
                    Some(other) => probe::refuse(process, other),
                    None => open = false,
                },
                _ = ticks.tick() => {
                    if rpc.dropped_frames() > dropped {
                        return Err(NOT_ACP.into());
                    }
                }
            }
        }
    };
    match answer {
        Ok(answer) => Ok(Answered::Yes(answer)),
        Err(RpcError::Remote { message, .. }) => {
            held.unanswered = false;
            Err(message)
        }
        Err(RpcError::Closed) => {
            let error = "The agent exited".to_string();
            let why = probe::with_stderr(process, error, grace).await;
            Ok(Answered::Exited(why))
        }
    }
}

/// Runs the method's own command in a terminal of its own, after the
/// agent's process stopped, until it exits: `Ok` on exit 0. A command still
/// open once a probe finds the agent ready is stopped: `Ok` too. All it
/// printed is published before this returns.
#[cfg(unix)]
async fn by_command(
    manager: &Arc<Manager>,
    entry: &AgentEntry,
    login: &Login,
    tx: &watch::Sender<SignInState>,
    pty: &mut Pty,
    held: &mut Held,
    other_ways: bool,
) -> Result<(), String> {
    if let Some(agent) = held.agent.take() {
        agent.stop(manager.options.probe.stop_grace).await;
    }
    let args: Vec<String> = entry.args.iter().chain(&login.args).cloned().collect();
    let mut env = BTreeMap::from([("TERM".to_string(), "xterm-256color".to_string())]);
    env.extend(entry.env.clone());
    env.extend(login.env.clone());
    let (engine_url, path) = (manager.iii_url(), manager.agent_path_for(entry));
    let cwd = held.tmp.as_ref().expect("the folder was made").path();
    let checked = Checked::without_key(entry).await?;
    let spec = SpawnSpec {
        short: false,
        command: &entry.command,
        args: &args,
        env: &env,
        engine_url: engine_url.as_deref(),
        iii_env: iii_cli_env(manager.options.builtins, entry),
        session: None,
        path: path.as_deref(),
        cwd,
        also: DISPLAY_ENV,
        checked: &checked,
    };
    let (terminal, mut output) = Terminal::open(&spec, COLS, ROWS)?;
    held.unanswered = true;
    to(tx, Phase::Terminal, |s| {
        (s.cols, s.rows) = (Some(COLS), Some(ROWS));
        s.other_ways = other_ways;
    });
    // A task of its own: what is printed as an end from outside stops the command still shows.
    let screen = pty.screen.clone();
    let printer = tokio::spawn(async move {
        let mut chunks = Vec::new();
        while output.recv_many(&mut chunks, 16).await > 0 {
            screen.send_modify(|s| chunks.drain(..).for_each(|c| s.push(&c)));
            // Each answer with output is a recorded call.
            tokio::time::sleep(PUBLISH_EVERY).await;
        }
    });
    let (terminal, _) = held.terminal.insert((terminal, printer));
    let repaint = tokio::time::sleep(Duration::ZERO);
    tokio::pin!(repaint);
    let mut repainting = false;
    let size = || {
        let state = tx.borrow();
        (state.cols.unwrap_or(COLS), state.rows.unwrap_or(ROWS))
    };
    // A command may stay open after it signed the agent in, as pi's does: a
    // probe after each change of its screen tells. Never for an agent that
    // was ready before, which the first probe would end.
    let cache = manager.cache(&entry.key).await;
    let watched = cache.is_none_or(|c| c.status != crate::cache::ProbeStatus::Ready);
    // `interval_at` takes no zero period.
    let every = manager
        .options
        .sign_in
        .ready_every
        .max(Duration::from_millis(1));
    let mut checks = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    checks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut probe: Option<tokio::task::JoinHandle<bool>> = None;
    // The screen's end at the last probe.
    let mut probed = 0;
    let exit = loop {
        tokio::select! {
            // In this order: a command that already ended is not stopped for
            // its ready agent, so its own exit code still counts.
            biased;
            code = terminal.wait() => break Some(code),
            _ = checks.tick(), if watched && probe.is_none() => {
                let end = pty.screen.borrow().end();
                if end != probed {
                    probed = end;
                    let (manager, key) = (manager.clone(), entry.key.clone());
                    // A task: the terminal goes on taking what is typed.
                    let asks = async move { manager.probe_unasked(&key).await };
                    probe = Some(tokio::spawn(asks));
                }
            }
            ready = async { probe.as_mut().expect("checked").await }, if probe.is_some() => {
                probe = None;
                if ready.unwrap_or(false) {
                    // It may have ended since `wait` last looked.
                    break terminal.reap();
                }
                // A tick that came due while the probe ran would start the next one at once.
                checks.reset();
            }
            Some(Input { typed, size: asked }) = pty.typed.recv() => {
                if let Some((cols, rows)) = asked {
                    let asked = (cols.clamp(2, MAX_COLS), rows.clamp(2, MAX_ROWS));
                    if asked != size() {
                        terminal.resize(asked.0, asked.1);
                        // Not `to`: that would clear `other_ways`.
                        tx.send_modify(|s| {
                            (s.cols, s.rows) = (Some(asked.0), Some(asked.1));
                            s.version += 1;
                        });
                    } else if !repainting {
                        // The kernel signals only a change, and programs compare sizes.
                        terminal.resize(asked.0, asked.1 - 1);
                        repaint.as_mut().reset(tokio::time::Instant::now() + REPAINT_AFTER);
                        repainting = true;
                    }
                }
                if let Some((data, permit)) = typed {
                    terminal.write(data, permit);
                }
            }
            () = &mut repaint, if repainting => {
                repainting = false;
                let (cols, rows) = size();
                terminal.resize(cols, rows);
            }
        }
    };
    pty.typed.close();
    let Some(code) = exit else {
        tracing::info!(agent = %entry.key, "the agent is signed in: the sign-in stops its command");
        // Before the stop: neither a cancel nor the time limit ends a check,
        // so the command gets its grace and all it printed is published.
        to(tx, Phase::Checking, |_| {});
        if let Some((terminal, mut printer)) = held.terminal.take() {
            let grace = manager.options.probe.stop_grace;
            // A task `run` waits for too: an end from outside (a changed
            // entry, the worker's stop) must not cut the stop short either.
            let stop = held.stopping.insert(tokio::spawn(async move {
                terminal.stop(grace).await;
                drain(&mut printer).await;
            }));
            let _ = stop.await;
            held.stopping = None;
        }
        return Ok(());
    };
    // `wait` killed what was left of its group: the rest of its output is on its way.
    if let Some((_, printer)) = &mut held.terminal {
        drain(printer).await;
    }
    held.terminal = None;
    match code {
        Some(0) => Ok(()),
        Some(code) => Err(format!("The sign-in command ended with code {code}.")),
        None => Err("The sign-in command was stopped.".into()),
    }
}

/// Waits until all a stopped command printed is on the screen, at most
/// `DRAIN`: a process the command left may hold the terminal.
#[cfg(unix)]
async fn drain(printer: &mut tokio::task::JoinHandle<()>) {
    if timeout(DRAIN, &mut *printer).await.is_err() {
        printer.abort();
    }
}

/// Starts the agent in `cwd` as the probe does and gives its `initialize`
/// answer; a refused offer of v2 starts it again on v1. `links`: the
/// sign-in's own process, told that links can be shown and given the display.
async fn start(
    manager: &Manager,
    entry: &AgentEntry,
    cwd: &Path,
    links: bool,
    agent: &mut Option<AgentProcess>,
) -> Result<(Value, mpsc::UnboundedReceiver<Inbound>), String> {
    let grace = manager.options.probe.stop_grace;
    let (engine_url, path) = (manager.iii_url(), manager.agent_path_for(entry));
    // The process that gets a new key has no use for the one before.
    let checked = match links {
        true => Checked::without_key(entry).await?,
        false => {
            let checked = Checked::of(entry, manager.host().as_ref()).await;
            checked.map_err(|unstarted| unstarted.why)?
        }
    };
    let spec = SpawnSpec {
        short: false,
        command: &entry.command,
        args: &entry.args,
        env: &entry.env,
        engine_url: engine_url.as_deref(),
        iii_env: iii_cli_env(manager.options.builtins, entry),
        session: None,
        path: path.as_deref(),
        cwd,
        also: if links { DISPLAY_ENV } else { &[] },
        checked: &checked,
    };
    let mut offer = wire::offer(entry.protocol, false);
    loop {
        let (started, inbound) = match process::spawn(&spec) {
            Ok(started) => started,
            Err(SpawnError::NotFound(_)) => {
                return Err(format!(
                    "`{}` was not found on the worker's PATH.",
                    entry.command
                ));
            }
            Err(SpawnError::Failed(e)) => return Err(e),
        };
        let started = agent.insert(started);
        let params = if links {
            started.rpc.take_links();
            wire::sign_in_params(offer)
        } else {
            wire::initialize_params(offer)
        };
        let limit = manager.options.probe.initialize;
        match probe::call(started, "initialize", params, limit).await {
            Ok(init) => return Ok((init, inbound)),
            Err(_) if started.rpc.refused_v2() && offer == Wire::V2 => {
                if let Some(old) = agent.take() {
                    old.stop(grace).await;
                }
                offer = Wire::V1;
            }
            Err(failure) => {
                let error = match failure {
                    Failure::SignIn(_) => "initialize asked for a sign-in".to_string(),
                    Failure::Other(error) => error,
                };
                return Err(probe::with_stderr(started, error, grace).await);
            }
        }
    }
}

/// What a person reads where an agent needs a sign-in. What the agent `said`
/// comes first for one of iii's own, whose sentences are made for them.
pub(crate) fn needed(entry: &AgentEntry, cache: &AgentCache, said: Option<&str>) -> String {
    let how = cache.sign_in_detail(&entry.command, &entry.args);
    let said = said.filter(|said| entry.kept_key().is_some() && !said.trim().is_empty());
    let Some(said) = said.map(|said| single_line(said, MAX_TEXT_CHARS)) else {
        return how;
    };
    format!("{} {how}", crate::quota::sentence(&said))
}

/// Whether the agent of `cache` can sign out over ACP: `auth.logout` on
/// v1; on v2 `auth/logout` comes with any sign-in method.
pub(crate) fn signs_out(cache: &AgentCache) -> bool {
    cache.caps.logout || (cache.protocol_version == Some(2) && !cache.auth_methods.is_empty())
}

impl Manager {
    /// Signs the agent out, then probes it; under its probe lock throughout.
    pub async fn sign_out(self: &Arc<Self>, key: &str) -> Result<AgentRow, String> {
        let (entry, _) = self.snapshot(key)?;
        if let Some(missing) = missing_adapter(self.options.builtins, &entry) {
            return Err(missing.into());
        }
        let name = &entry.name;
        let one = self.probe_lock(key);
        let _one = one.lock().await;
        // After the lock, as a probe checks: a shutdown may have come while it waited.
        if self.is_closing() {
            return Err(STOPPING.into());
        }
        // Again: the entry may have changed while it waited.
        if self.snapshot(key)?.0.fingerprint() != entry.fingerprint() {
            return Err(CHANGED.into());
        }
        let Some(signing_out) = self.sign_ins.sign_out(key) else {
            return Err(format!("A sign-in to {name} is running. Cancel it first."));
        };
        if let Some(kept) = entry.kept_key() {
            let gone = kept.forget(self.host().as_ref()).await;
            // Also when it failed: the key may be gone without a word of it.
            self.sign_ins.raise(key);
            drop(signing_out);
            let row = self.probe_row(key).await;
            gone.map_err(|why| format!("{name} did not sign out. {why}"))?;
            tracing::info!(agent = %key, "the agent's key is deleted");
            return Ok(AgentRow {
                note: Some(kept.still_valid()),
                ..row?
            });
        }
        let grace = self.options.probe.stop_grace;
        let did_not = || format!("{name} did not sign out.");
        let tmp = probe::temp_folder().map_err(|_| did_not())?;
        let mut agent = None;
        let started = start(self, &entry, tmp.path(), false, &mut agent).await;
        // `unsure`: the agent may have signed out without saying so.
        let mut unsure = false;
        let outcome = match started {
            Err(_) => {
                tracing::warn!(agent = %key, "the agent did not start for the sign-out");
                Err(did_not())
            }
            Ok((init, mut inbound)) => {
                let process = agent.as_ref().expect("the process started");
                let mut told = AgentCache::new("");
                told.absorb_initialize(&init);
                if signs_out(&told) {
                    let logout = match process.rpc.wire() {
                        Wire::V1 => "logout",
                        Wire::V2 => "auth/logout",
                    };
                    let limit = self.options.probe.initialize;
                    let answer = timeout(limit, process.rpc.request(logout, json!({})));
                    tokio::pin!(answer);
                    let answer = loop {
                        tokio::select! {
                            answer = &mut answer => break answer,
                            Some(message) = inbound.recv() => probe::refuse(process, message),
                        }
                    };
                    match answer {
                        Ok(Ok(_)) => Ok(()),
                        Ok(Err(RpcError::Remote { code, .. })) => {
                            tracing::warn!(agent = %key, code, "the agent did not sign out");
                            Err(did_not())
                        }
                        Ok(Err(RpcError::Closed)) | Err(_) => {
                            tracing::warn!(agent = %key, "the agent did not sign out");
                            unsure = true;
                            Err(did_not())
                        }
                    }
                } else {
                    Err(format!("{name} cannot sign out from here."))
                }
            }
        };
        // Before the stop: a turn that starts meanwhile must not reuse a process from before.
        if outcome.is_ok() || unsure {
            self.sign_ins.raise(key);
        }
        if let Some(agent) = agent.take() {
            agent.stop(grace).await;
        }
        // After the stop: the agent may still write in it.
        drop(tmp);
        drop(signing_out);
        if !unsure {
            outcome?;
        }
        let row = self.probe_row(key).await;
        if unsure {
            return row
                .ok()
                .filter(|r| r.state == "sign_in")
                .ok_or_else(did_not);
        }
        let row = row?;
        if row.state == "ready" {
            return Err(format!(
                "{name} still answers after the sign-out. It may have another sign-in, such as an API key."
            ));
        }
        tracing::info!(agent = %key, "the agent signed out");
        Ok(row)
    }
}

/// A method's id: `methodId` (v2), else `id`.
fn method_id(method: &Value) -> Option<String> {
    let id = method.get("methodId").or_else(|| method.get("id"));
    id.and_then(Value::as_str).map(str::to_string)
}

/// The methods a sign-in from here can run: no `type`, `agent`, or on unix
/// `terminal`, and no key asked of us. Those not in `known` (listed only
/// because links can be shown) first; each group in the agent's order.
pub(crate) fn usable(offered: &[Value], known: &[String]) -> Vec<Method> {
    let mut methods: Vec<(bool, Method)> = offered
        .iter()
        .filter(|m| m.pointer("/_meta/api-key").is_none())
        .filter_map(|m| {
            let login = match m.get("type") {
                None | Some(Value::Null) => None,
                Some(t) if t == "agent" => None,
                Some(t) if t == "terminal" && cfg!(unix) => Some(login_of(m)?),
                Some(_) => return None,
            };
            let id = method_id(m).filter(|id| !id.is_empty())?;
            let text = |key: &str| m[key].as_str().map(str::to_string);
            let method = Method {
                name: text("name").unwrap_or_else(|| id.clone()),
                description: text("description").unwrap_or_default(),
                id,
                login,
            };
            Some((known.contains(&method.id), method))
        })
        .collect();
    // Stable: the agent's order holds within each group.
    methods.sort_by_key(|(known, _)| *known);
    methods.into_iter().map(|(_, m)| m).collect()
}

/// A terminal method's `args` (absent, or strings) and `env`: absent, a map
/// of strings (version 1), or a list of `{name, value}` (version 2) where
/// the last of a name wins. `None` for anything else.
fn login_of(method: &Value) -> Option<Login> {
    let args = match method.get("args") {
        None => vec![],
        Some(args) => args
            .as_array()?
            .iter()
            .map(|a| a.as_str().map(str::to_string))
            .collect::<Option<_>>()?,
    };
    let env = match method.get("env") {
        None => BTreeMap::new(),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
            .collect::<Option<_>>()?,
        Some(Value::Array(list)) => list
            .iter()
            .map(|pair| {
                let text = |key: &str| pair.get(key)?.as_str().map(str::to_string);
                Some((text("name")?, text("value")?))
            })
            .collect::<Option<_>>()?,
        Some(_) => return None,
    };
    Some(Login { args, env })
}

fn is_web(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// Whether the sign-in's process gets a display from the worker or its entry.
fn has_display(entry: &AgentEntry) -> bool {
    let parent = |k: &str| std::env::var(k).ok();
    let env = process::child_env(&parent, &entry.env, None, &[], None, DISPLAY_ENV);
    env.iter()
        .any(|(k, v)| (k == "DISPLAY" || k == "WAYLAND_DISPLAY") && !v.is_empty())
}

/// The one word of `message` shaped like a code (`ABCD-EFGH`): two or more
/// groups of at least three ASCII upper-case letters or digits joined by `-`.
fn code(message: &str) -> Option<String> {
    let shaped = |word: &&str| {
        let groups: Vec<&str> = word.split('-').collect();
        groups.len() >= 2
            && groups.iter().all(|g| {
                g.len() >= 3
                    && g.bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            })
    };
    let mut codes = message
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| c.is_ascii_punctuation()))
        .filter(shaped);
    match (codes.next(), codes.next()) {
        (Some(one), None) => Some(one.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_the_one_word_shaped_like_one() {
        assert_eq!(code("code ABCD-EFGH."), Some("ABCD-EFGH".into()));
        assert_eq!(code("(ABC-123-XYZ9)"), Some("ABC-123-XYZ9".into()));
        for none in [
            "one-time code",
            "AB-CD",
            "ABCD-EFGH or WXYZ-2345",
            "2026-12-15",
            "no code here",
            "",
        ] {
            assert_eq!(code(none), None, "{none}");
        }
    }

    #[test]
    fn methods_drop_what_cannot_run_and_put_new_ones_first() {
        let offered = [
            json!({"id": "login", "name": "Log in"}),
            json!({"id": "k", "name": "Key", "_meta": {"api-key": {}}}),
            json!({"id": "t", "name": "Terminal", "type": "terminal"}),
            json!({"methodId": "device", "name": "Device", "type": "agent", "description": "d"}),
            json!({"id": "other", "type": "env_var"}),
        ];
        let methods = usable(&offered, &["login".to_string()]);
        let ids: Vec<&str> = methods.iter().map(|m| m.id.as_str()).collect();
        if cfg!(unix) {
            assert_eq!(ids, ["t", "device", "login"]);
        } else {
            assert_eq!(ids, ["device", "login"]);
        }
        let device = methods.iter().find(|m| m.id == "device").unwrap();
        assert_eq!(device.description, "d");
        assert_eq!(device.login, None);
    }

    #[cfg(unix)]
    #[test]
    fn terminal_methods_carry_their_args_and_env() {
        let terminal = |id: &str, extra: Value| {
            let mut method = json!({"id": id, "type": "terminal"});
            for (key, value) in extra.as_object().unwrap() {
                method[key] = value.clone();
            }
            method
        };
        let offered = [
            terminal("map", json!({"args": ["--login"], "env": {"A": "1"}})),
            terminal(
                "list",
                json!({"env": [{"name": "A", "value": "1"}, {"name": "B", "value": "2"}, {"name": "A", "value": "3"}]}),
            ),
            terminal("bare", json!({})),
            terminal("number", json!({"args": ["--login", 1]})),
            terminal("string", json!({"env": "A=1"})),
            terminal("key", json!({"_meta": {"api-key": {}}})),
        ];
        let methods = usable(&offered, &[]);
        let logins: Vec<(&str, Login)> = methods
            .iter()
            .map(|m| (m.id.as_str(), m.login.clone().unwrap()))
            .collect();
        let env = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let expected = [
            (
                "map",
                Login {
                    args: vec!["--login".into()],
                    env: env(&[("A", "1")]),
                },
            ),
            (
                "list",
                Login {
                    args: vec![],
                    env: env(&[("A", "3"), ("B", "2")]),
                },
            ),
            ("bare", Login::default()),
        ];
        assert_eq!(logins, expected);
    }

    #[test]
    fn an_entry_can_give_the_display() {
        let entry = |env: Value| {
            crate::config::check_agent("x", &json!({"command": "x", "env": env})).unwrap()
        };
        assert!(has_display(&entry(json!({"DISPLAY": ":0"}))));
        assert!(has_display(&entry(json!({"WAYLAND_DISPLAY": "wayland-0"}))));
    }

    #[test]
    fn traces_mask_what_the_agent_wrote() {
        let (url, message, code) = ("https://example.com/device", "Enter ABCD-EFGH", "ABCD-EFGH");
        let state = |phase, secret| SignInState {
            id: "the-id".into(),
            agent: "a".into(),
            state: phase,
            version: 2,
            methods: vec![],
            no_display: false,
            other_ways: false,
            cols: None,
            rows: None,
            owner: None,
            secret: Some(secret),
        };
        let waiting = Secret {
            url: Some(url.into()),
            message: Some(message.into()),
            code: Some(code.into()),
            ..Secret::default()
        };
        let failed = Secret {
            message: Some(message.into()),
            ..Secret::default()
        };
        let printed = Secret {
            output: Some("RW50ZXIgdGhlIGtleTo=".into()),
            output_start: Some(0),
            ..Secret::default()
        };
        let mut terminal = state(Phase::Terminal, printed);
        (terminal.cols, terminal.rows) = (Some(80), Some(24));
        for state in [
            state(Phase::Waiting, waiting),
            state(Phase::Failed, failed),
            terminal,
        ] {
            let value = serde_json::to_value(&state).unwrap();
            let (traced, _) = iii_helpers::observability::redact_and_truncate(&value, None);
            for secret in ["example.com", "ABCD", "Enter", "RW50ZXIg"] {
                assert!(!traced.contains(secret), "{secret} in {traced}");
            }
            assert!(traced.contains("the-id"), "{traced}");
            let phase = serde_json::to_value(state.state).unwrap();
            assert!(traced.contains(phase.as_str().unwrap()), "{traced}");
        }
        let input = json!({"id": "the-id", "secret_data": "hunter2", "cols": 80, "rows": 24});
        let (traced, _) = iii_helpers::observability::redact_and_truncate(&input, None);
        assert!(!traced.contains("hunter2"), "{traced}");
        assert!(traced.contains("the-id"), "{traced}");
    }

    #[test]
    fn a_changed_entry_ends_only_the_sign_ins_it_did_not_start() {
        let sign_ins = SignIns::default();
        let mut ends = vec![];
        for (id, fingerprint) in [("old", "before"), ("new", "after")] {
            let (_tx, state) = watch::channel(SignInState {
                id: id.into(),
                agent: "a".into(),
                state: Phase::Waiting,
                version: 2,
                methods: vec![],
                no_display: false,
                other_ways: false,
                cols: None,
                rows: None,
                owner: None,
                secret: None,
            });
            let (end, ended) = mpsc::unbounded_channel();
            let record = Record {
                agent: "a".into(),
                fingerprint: fingerprint.into(),
                state,
                tx: Weak::new(),
                screen: watch::channel(Screen::default()).1,
                end,
                input: mpsc::unbounded_channel().0,
                waiting: Arc::new(Semaphore::new(MAX_WAITING)),
                choice: None,
            };
            sign_ins.records().insert(id.into(), record);
            ends.push(ended);
        }
        sign_ins.end(Some("a"), Some("after"), (Phase::Failed, Some(CHANGED)));
        assert!(ends[0].try_recv().is_ok());
        assert!(ends[1].try_recv().is_err());
    }

    #[test]
    fn the_state_leaves_out_what_its_phase_does_not_have() {
        let state = SignInState {
            id: "i".into(),
            agent: "a".into(),
            state: Phase::Starting,
            version: 1,
            methods: vec![],
            no_display: false,
            other_ways: false,
            cols: None,
            rows: None,
            owner: None,
            secret: Some(Secret {
                message: Some("m".into()),
                ..Secret::default()
            }),
        };
        assert_eq!(
            serde_json::to_value(&state).unwrap(),
            json!({"id": "i", "agent": "a", "state": "starting", "version": 1, "secret": {"message": "m"}})
        );
    }
}
