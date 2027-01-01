//! The worker: an iii Chat harness that drives the interactive Claude Code
//! CLI in its own background sessions, and mirrors it both ways.
//!
//! - A message sent from the Chat is pasted into the conversation's
//!   background session (`claude --bg`), where the real, interactive Claude
//!   Code runs (not the Agent SDK): claude.ai connectors such as Claude
//!   Design, slash commands, the same version and login as the terminal.
//!   One sent while Claude Code works is typed into the running turn at
//!   once, as in the terminal (`steer.rs`, H24).
//! - Everything Claude Code writes to its session transcript
//!   (`~/.claude/projects/<cwd>/<session>.jsonl`) is copied into the Chat:
//!   assistant text, thinking, tool calls and their results; token by token
//!   through the stream proxy when it runs.
//! - A prompt typed into the same session (`claude attach <id>`) becomes a
//!   Chat message too: the worker sends it with `harness::send`, so the Chat
//!   shows the turn as working and its Stop button reaches the session.
//! - Claude Code's dialogs come to the Chat: AskUserQuestion and permission
//!   prompts become question cards (hooks), sub-agents become child
//!   conversations, the Chat's model and effort pickers restart the session
//!   with `--model` and `--effort`, attachments are saved and named in the
//!   prompt, and output that starts without a prompt opens a turn of its own.
//!
//! Contract: tech-specs/2026-12-chat-harnesses (sections 6 to 9, H24).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::Result;
use iii_sdk::{Capture, Error, IIIClient, RegisterFunction, Source};
use serde_json::{Value, json};

use crate::accounts::{AccountSource, TmuxAccounts};
use crate::cli::config::{Config, NAME, NS, WORKER};
use crate::cli::hooks::{self, ProxyEnv};
use crate::cli::pane::Pane;
use crate::cli::sess::{SavedChild, SavedSession, SavedState, Sess};
use crate::cli::surface::{self, Capabilities, Description, SessionList, SessionRow};
use crate::cli::util::{now_ms, sleep_ms};

pub const POLL_MS: u64 = 250;
/// How often the files of the background shells and monitors are read.
const BG_TICK_MS: u64 = 500;
/// How long a save waits for more changes before it writes.
const SAVE_DELAY_MS: u64 = 500;
/// The first and the longest wait before a failed save is tried again.
const SAVE_RETRY_MS: u64 = 1_000;
const SAVE_RETRY_MAX_MS: u64 = 60_000;

#[derive(Default)]
pub struct World {
    pub sessions: HashMap<String, Sess>,
    /// Claude Code agent id -> the sub-agent's Chat session id.
    pub by_agent: HashMap<String, String>,
    /// The deleted conversations a daemon may still list a session of.
    pub deleted: Vec<crate::cli::sess::Deleted>,
}

pub struct Worker {
    pub iii: IIIClient,
    /// The tmux worker's Claude Code accounts (the provider's own source).
    pub accounts: Arc<dyn AccountSource>,
    pub config: Config,
    world: Mutex<World>,
    /// The attach client of each conversation's background session.
    panes: Mutex<HashMap<String, Arc<Pane>>>,
    /// The Claude Code of each conversation that runs over the stream.
    pub(crate) links: crate::cli::link::open::Links,
    pub hooks_on: AtomicBool,
    pub stream_on: AtomicBool,
    /// Resolved once the turns the harness still runs are picked up again.
    resumed: tokio::sync::watch::Sender<bool>,
    /// Why the boot could not finish (its settings file): turns that would
    /// start Claude Code are refused with it.
    boot_error: std::sync::OnceLock<String>,
    /// What Claude Code starts with (`hooks::settings`), for each
    /// conversation's own file. Made at the boot.
    pub(crate) settings: std::sync::OnceLock<Value>,
    /// A save is due, and one writer (a delayed or retrying save) owns it.
    save_pending: AtomicBool,
    /// Held from the snapshot through the rename: one writer of
    /// `sessions.json` (and its temporary file) at a time.
    saving: Mutex<()>,
    /// Held while an answer keeps what lets later messages through, or the
    /// person turns it on or off: the later of the two stands.
    pub(crate) grants: tokio::sync::Mutex<()>,
    /// What `claude --version` last said, where the binary's name doesn't
    /// (`needs.rs`).
    pub(crate) version_said: Mutex<Option<String>>,
    /// The last self-check of Claude Code: (its resolved binary, what is missing).
    check: Mutex<Option<(String, Option<String>)>>,
    checking: AtomicBool,
    /// The sessions in the person's terminals (`terminals.rs`).
    pub(crate) terminals: Mutex<crate::cli::terminals::Terminals>,
    /// Where this worker's background item `rev`s start (its start, in ms
    /// since 1970): above every earlier worker's, so a `rev` never goes back
    /// for the same item across a restart (H26).
    pub(crate) bg_base: u64,
    /// The mode each conversation's transcript last named, for
    /// `claude-code::permissions::check`.
    pub(crate) modes_seen: Mutex<HashMap<String, crate::cli::check::Seen>>,
    /// Tests: the engine calls made, each answered `{}` instead of sent
    /// (None: sent, to an engine that is not there).
    #[cfg(test)]
    pub calls: Mutex<Option<Vec<(String, Value)>>>,
    /// Tests: what a recorded call answers, by function, in place of `{}`.
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    pub replies:
        Mutex<std::collections::HashMap<String, Arc<dyn Fn(&Value) -> Value + Send + Sync>>>,
}

fn internal() -> Value {
    json!({ "internal": true })
}

/// How long reading the last lines of the transcripts may take as the worker
/// stops.
const LAST_READ: Duration = Duration::from_secs(2);

impl Worker {
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Runs `f` on the session `id`, if the worker follows it.
    pub fn with<R>(&self, id: &str, f: impl FnOnce(&mut Sess) -> R) -> Option<R> {
        self.world().sessions.get_mut(id).map(f)
    }

    pub fn pane(&self, id: &str) -> Option<Arc<Pane>> {
        self.panes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .filter(|p| p.alive())
            .cloned()
    }

    pub fn set_pane(&self, id: &str, pane: Option<Arc<Pane>>) {
        let mut panes = self.panes.lock().unwrap_or_else(|p| p.into_inner());
        let old = match pane {
            Some(p) => panes.insert(id.to_string(), p),
            None => panes.remove(id),
        };
        if let Some(old) = old {
            old.close();
        }
    }

    pub async fn wait_resumed(&self) {
        let mut rx = self.resumed.subscribe();
        let _ = rx.wait_for(|done| *done).await;
    }

    /// The turns the last run left running are picked up again.
    pub fn is_resumed(&self) -> bool {
        *self.resumed.borrow()
    }

    #[cfg(test)]
    pub fn mark_resumed(&self) {
        self.resumed.send_replace(true);
    }

    /// The transcript Claude Code writes for a conversation (or a sub-agent).
    pub fn jsonl_path(&self, id: &str) -> Option<PathBuf> {
        if let Some(file) = self.subagent_transcript(id) {
            return Some(file);
        }
        let (file, cwd, claude) = self.with(id, |s| {
            (s.file.clone(), s.cwd.clone(), s.claude_session_id.clone())
        })?;
        if let Some(file) = file {
            return file.exists().then_some(file);
        }
        transcript_file(&self.claude_config(id).config_dir, &cwd, claude.as_deref()?)
    }

    // -----------------------------------------------------------------------
    // State on disk

    /// Reads `sessions.json` back. The background items whose state
    /// changed while the worker was away, as (conversation, item id).
    pub async fn load_state(&self) -> Vec<(String, String)> {
        let mut changed = Vec::new();
        let Ok(raw) = tokio::fs::read(self.config.state_file()).await else {
            return changed;
        };
        let Ok(saved) = serde_json::from_slice::<SavedState>(&raw) else {
            tracing::warn!("sessions.json unreadable; starting without the saved conversations");
            return changed;
        };
        self.world().deleted = saved.deleted;
        *self.terminals() = saved.terminals;
        let mut restored = 0;
        for mut saved in saved.sessions {
            self.restore_inline(&mut saved).await;
            let mut s = Sess::new(&saved.session_id, &saved.cwd);
            s.bg = saved.bg;
            s.claude_session_id = saved.claude_session_id;
            s.way = saved.way;
            s.began = saved.began.map(|mut began| {
                began.want.after_restart();
                for uuid in &began.lines {
                    self.links.said.note(uuid, &began.turn);
                }
                // Not one whose files were still being saved: `resume_turns` says so.
                let steers = saved.steers.iter().filter(|s| s.text.is_some()).cloned();
                began.left = Some(crate::cli::link::again::Left {
                    read_to: saved.offset,
                    time: saved.last_ts.clone(),
                    steers: steers.map(crate::cli::steer::restored).collect(),
                });
                began
            });
            s.process = saved.process;
            s.offset = saved.offset;
            s.started = saved.started;
            s.launch = saved.launch;
            s.last_ts = saved.last_ts;
            s.account = saved.account;
            s.config_dir = saved.config_dir;
            s.deleted_children = saved.deleted_children;
            s.left = saved.left;
            s.delegated = saved.delegated;
            s.limited = saved.limited;
            s.instructions = saved.instructions;
            s.said = saved.said;
            s.steers = saved
                .steers
                .into_iter()
                .map(crate::cli::steer::restored)
                .collect();
            s.background = saved.background;
            s.background.restore(now_ms());
            s.in_use = saved.in_use;
            s.switch_to = saved.switch_to;
            s.behind = saved.behind;
            if s.way == crate::cli::link::way::Way::Stream {
                s.behind.iter_mut().for_each(|b| b.want.after_restart());
            }
            s.held = saved.held;
            s.let_through = saved.let_through;
            s.prompt = saved.prompt;
            let command = saved.shell.as_deref().map(crate::cli::put_back::Typed::new);
            s.typed = saved.typed.or(command);
            s.pasted = saved.pasted;
            s.kept = Arc::new(saved.kept.into());
            s.stop_owed = saved.stop_owed;
            s.due = saved.due;
            s.away = saved.away;
            s.copies = saved.copies;
            s.moved_to = saved.moved_to;
            s.outside = saved.outside;
            for (call, function) in saved.calls {
                s.calls.insert(call, function);
            }
            let id = s.session_id.clone();
            {
                let mut w = self.world();
                w.sessions.insert(id.clone(), s);
            }
            // Whatever Claude Code wrote while the worker was away is not
            // replayed; the messages sent into a turn that it ran meanwhile
            // are not on their way any more.
            // Up to one point for all: what comes after it is read live.
            if let Some(end) = self.transcript_end(&id) {
                self.messages_while_away(&id, end);
                self.peers_while_away(&id, end);
                self.moved_while_away(&id, end);
                for item in self.bg_catch_up(&id, end) {
                    changed.push((id.clone(), item));
                }
                self.skip_to(&id, end);
            }
            for child in saved.children {
                let Some(cid) = self.new_child(&id, &child.agent_id, &child.session_id) else {
                    continue;
                };
                self.with(&cid, |c| {
                    c.done = child.done;
                    c.title = child.title.clone();
                    c.ready = true;
                    c.seeded = true;
                    c.last_ts = child.last_ts.clone();
                });
                self.skip_to_end(&cid);
                // Its newest line is newer than the one saved: resumed while
                // the worker was away (`revive_if_resumed`).
                self.with(&cid, |c| {
                    c.wrote_while_away = c.done && c.last_ts > child.last_ts;
                });
            }
            restored += 1;
        }
        tracing::info!(restored, "conversations restored");
        changed
    }

    /// Saves the state soon (several changes in a row make one write).
    pub fn save_state(self: &Arc<Self>) {
        if self.save_pending.swap(true, Ordering::SeqCst) {
            return;
        }
        self.spawn_save(SAVE_DELAY_MS);
    }

    /// Writes the save still due, now: the worker stops, and a save waiting
    /// out its delay would be dropped with the runtime.
    pub async fn flush_state(self: &Arc<Self>) {
        let me = self.clone();
        if let Ok(true) = tokio::task::spawn_blocking(move || me.write_state()).await {
            // Still due and owned by no other save: keep trying while the
            // runtime lasts.
            self.spawn_save(SAVE_RETRY_MS);
        }
    }

    /// Writes the state now and waits for the write: what must be on disk
    /// before a step goes on (the account a "Switch now" chose, before it
    /// stops Claude Code). On an error a writer tries again, later and
    /// later, as after any failed save (it owns the save still due).
    pub async fn save_now(self: &Arc<Self>) -> Result<(), String> {
        self.save_pending.store(true, Ordering::SeqCst);
        let me = self.clone();
        match tokio::task::spawn_blocking(move || me.write_state_now()).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err((error, owned))) => {
                if owned {
                    self.spawn_save(SAVE_RETRY_MS);
                }
                Err(error)
            }
            Err(error) => {
                // The write never ran: the save is still due.
                if !self.save_pending.swap(true, Ordering::SeqCst) {
                    self.spawn_save(SAVE_RETRY_MS);
                }
                Err(error.to_string())
            }
        }
    }

    /// [`Self::write_state`], with its error, and whether the save still
    /// due is the caller's to try again (no newer save took it over).
    fn write_state_now(&self) -> Result<(), (String, bool)> {
        let _writing = self.saving.lock().unwrap_or_else(|p| p.into_inner());
        self.save_pending.store(false, Ordering::SeqCst);
        let state = self.snapshot();
        let file = self.config.state_file();
        let tmp = file.with_extension("json.tmp");
        let written = serde_json::to_vec_pretty(&state)
            .map_err(anyhow::Error::from)
            .and_then(|text| hooks::write_private(&tmp, &text))
            .and_then(|_| Ok(std::fs::rename(&tmp, &file)?));
        written.map_err(|error| {
            tracing::warn!(%error, "saving sessions.json failed; trying again later");
            let owned = !self.save_pending.swap(true, Ordering::SeqCst);
            (format!("{error:#}"), owned)
        })
    }

    /// The writer of a due save: after `delay`, and again, later and later,
    /// while its write fails and no newer save took it over.
    fn spawn_save(self: &Arc<Self>, mut delay: u64) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                sleep_ms(delay).await;
                let w = me.clone();
                if !matches!(
                    tokio::task::spawn_blocking(move || w.write_state()).await,
                    Ok(true)
                ) {
                    return;
                }
                delay = (delay * 2).clamp(SAVE_RETRY_MS, SAVE_RETRY_MAX_MS);
            }
        });
    }

    /// Writes `sessions.json` if a save is due. Serialized from the snapshot
    /// through the rename: a second writer would truncate the temporary file
    /// the first still writes, and the first would then write into the
    /// published file. A change after the flag is cleared schedules another
    /// save, which waits here for this one.
    ///
    /// A failed write leaves the save due (a child's deletion must not be
    /// lost to a full disk), and every try takes a new snapshot, so a retry
    /// never publishes an older state over a newer one. True when the caller
    /// owns the retry: no change scheduled a save of its own meanwhile.
    fn write_state(&self) -> bool {
        let _writing = self.saving.lock().unwrap_or_else(|p| p.into_inner());
        if !self.save_pending.swap(false, Ordering::SeqCst) {
            return false;
        }
        let state = self.snapshot();
        let file = self.config.state_file();
        let tmp = file.with_extension("json.tmp");
        let written = serde_json::to_vec_pretty(&state)
            .map_err(anyhow::Error::from)
            .and_then(|text| hooks::write_private(&tmp, &text))
            .and_then(|_| Ok(std::fs::rename(&tmp, &file)?));
        let Err(error) = written else {
            return false;
        };
        tracing::warn!(%error, "saving sessions.json failed; trying again later");
        !self.save_pending.swap(true, Ordering::SeqCst)
    }

    fn snapshot(&self) -> SavedState {
        // Before the world: neither lock is ever taken inside the other.
        let terminals = self.terminals().clone();
        let w = self.world();
        let mut sessions = Vec::new();
        for s in w.sessions.values().filter(|s| s.parent.is_none()) {
            let children = s
                .children
                .iter()
                .filter_map(|(agent, cid)| {
                    // Only children the Chat confirmed: a restored child is
                    // ready and skips its transcript, and one still being
                    // created is opened again by the next boot's scan.
                    w.sessions.get(cid).filter(|c| c.ready).map(|c| SavedChild {
                        agent_id: agent.clone(),
                        session_id: cid.clone(),
                        title: c.title.clone(),
                        done: c.done,
                        last_ts: c.last_ts.clone(),
                    })
                })
                .collect();
            sessions.push(SavedSession {
                session_id: s.session_id.clone(),
                cwd: s.cwd.clone(),
                bg: s.bg.clone(),
                claude_session_id: s.claude_session_id.clone(),
                way: s.way,
                began: self.began_now(s),
                process: s.process.clone(),
                // A line half read is read whole after a restart.
                offset: s.offset.saturating_sub(s.partial.len() as u64),
                started: s.started,
                calls: s
                    .calls
                    .newest(500)
                    .into_iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
                launch: s.launch.clone(),
                last_ts: s.last_ts.clone(),
                account: s.account.clone(),
                config_dir: s.config_dir.clone(),
                children,
                deleted_children: s.deleted_children.clone(),
                left: s.left.clone(),
                delegated: s.delegated,
                limited: s.limited,
                instructions: s.instructions.clone(),
                said: s.said.clone(),
                steers: s.steers.clone(),
                background: s.background.stored(),
                in_use: s.in_use.clone(),
                switch_to: s.switch_to.clone(),
                behind: crate::cli::behind::saved(s),
                held: s.held.clone(),
                let_through: s.let_through.clone(),
                prompt: s.prompt.clone(),
                typed: s.typed.clone(),
                shell: None,
                pasted: s.pasted,
                kept: s.kept.load(Ordering::SeqCst),
                stop_owed: s.stop_owed.clone(),
                due: s.due.clone(),
                away: s.away.clone(),
                copies: s.copies.clone(),
                moved_to: s.moved_to.clone(),
                outside: s.outside,
            });
        }
        let deleted = w.deleted.clone();
        drop(w);
        for session in &mut sessions {
            self.keep_inline(session);
        }
        SavedState {
            sessions,
            deleted,
            terminals,
        }
    }

    // -----------------------------------------------------------------------
    // The harness catalogue

    /// The catalogue entry. Answers at once: the self-check of Claude Code
    /// runs in the background, once per binary, and its last result is used.
    async fn describe(self: &Arc<Self>) -> Value {
        let detail: Option<String> = match std::fs::canonicalize(&self.config.claude_bin) {
            Err(_) => Some(format!(
                "Claude Code not found at {}",
                self.config.claude_bin.display()
            )),
            Ok(binary) => {
                let key = binary.to_string_lossy().into_owned();
                let known = self.check.lock().unwrap_or_else(|p| p.into_inner()).clone();
                match known {
                    Some((checked, missing)) if checked == key => missing,
                    other => {
                        self.spawn_check(key);
                        // The previous binary's result until this one is checked.
                        other.and_then(|(_, missing)| missing)
                    }
                }
            }
        };
        let state = if detail.is_none() { "ready" } else { "install" };
        let description = Description {
            id: NS.into(),
            name: NAME.into(),
            worker: WORKER.into(),
            state: state.into(),
            detail,
            description: "The interactive Claude Code, in Claude Code's own background sessions. What you type in the terminal (claude attach) shows here, and the other way around.".into(),
            // The apps draw the Claude Code mark they carry (harness catalogue `mark`).
            mark: "claude-code".into(),
            capabilities: Capabilities {
                model: true,
                effort: true,
                attachments: true,
                attachment_mentions: true,
                stop: true,
                compact: self.config.compact,
                // A conversation runs on its Claude Code account (the turn's
                // `account`): Claude Code signed in as it (`folder.rs`), the
                // stream proxy its safety net. Declared even with the proxy
                // off or not started: without the account the worker could
                // not tell a pinned conversation from a global one, and would
                // run it on the global sign-in; with it, a pinned turn fails
                // before Claude Code starts (`launch_refusal`).
                accounts: true,
                // `harness::retry` re-runs a failed turn (`retry: true`).
                retry: true,
                // A message sent while a turn runs is typed into Claude Code
                // at once (`claude-code::harness::steer`, `steer.rs`).
                steer: true,
                // Its prompt hook gives it to Claude Code beside the message.
                said: self.hooks_on.load(Ordering::SeqCst),
                // The background shells and monitors, from the transcript
                // and the task files (`claude-code::background::*`, H26).
                background: true,
                // Permission cards v2, relay states, `claude-code::permissions::*`.
                permissions: true,
                // A sub-agent's turn (`parent_session_id`) runs clamped:
                // never bypass, its own settings, cards only the person
                // answers (`delegated.rs`, H32).
                delegation: true,
                // An iii side chat of the conversation may do what it may:
                // `claude-code::permissions::check` (`check.rs`, H38).
                side_chats: true,
                // Given in its system prompt, after the iii note.
                instructions: !crate::cli::turns::has_prompt_file(&self.config.claude_args),
                // Its gate asks `harness::limits::check` (`limited.rs`).
                limits: self.hooks_on.load(Ordering::SeqCst),
            },
        };
        serde_json::to_value(description).unwrap_or_default()
    }

    /// Checks Claude Code (`key`: its resolved binary) in the background.
    pub fn spawn_check(self: &Arc<Self>, key: String) {
        if self.checking.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            let missing = crate::cli::bg::check(&me.config)
                .await
                .err()
                .map(|e| e.to_string());
            match &missing {
                Some(problem) => {
                    tracing::warn!(binary = %key, %problem, "Claude Code self-check failed")
                }
                None => tracing::info!(binary = %key, "Claude Code self-check passed"),
            }
            *me.check.lock().unwrap_or_else(|p| p.into_inner()) = Some((key, missing));
            me.checking.store(false, Ordering::SeqCst);
        });
    }

    // -----------------------------------------------------------------------
    // Following everything

    fn spawn_loops(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(POLL_MS));
            loop {
                tick.tick().await;
                let (mains, children): (Vec<String>, Vec<String>) = {
                    let w = me.world();
                    let mains = w
                        .sessions
                        .values()
                        .filter(|s| s.parent.is_none())
                        .map(|s| s.session_id.clone())
                        .collect();
                    let children = w
                        .sessions
                        .values()
                        .filter(|s| s.parent.is_some() && s.ready && !s.done)
                        .map(|s| s.session_id.clone())
                        .collect();
                    (mains, children)
                };
                for id in mains.iter().chain(children.iter()) {
                    let me = me.clone();
                    let id = id.clone();
                    tokio::spawn(async move { me.poll_session(&id).await });
                }
                for id in mains {
                    let me = me.clone();
                    tokio::spawn(async move { me.scan_children(&id).await });
                }
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(3));
            loop {
                tick.tick().await;
                me.liveness().await;
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(30));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                me.end_unused().await;
            }
        });
        // Removed permission rules (D13), on a loop of their own: a pass may
        // wait on the daemon for a minute, and turns' liveness does not. One
        // pass at a time: the next starts once the last one ended.
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(3));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                me.rules_tick().await;
            }
        });
        // Dialogs with no card (terminal cards, D18).
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tick.tick().await;
                me.terminal_tick().await;
            }
        });
        // The account in use, written again where a write failed (D400).
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tick.tick().await;
                me.in_use_tick();
            }
        });
        // The sessions in the person's terminals that no conversation has.
        // Looked for, not watched: a terminal that is killed leaves its record
        // as it was, and a first message goes into a folder made for it.
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(2));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                me.terminals_tick().await;
            }
        });
        // The background shells' and monitors' files (H26).
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(BG_TICK_MS));
            loop {
                tick.tick().await;
                for root in me.bg_due() {
                    let me = me.clone();
                    tokio::spawn(async move { me.bg_tick(&root).await });
                }
            }
        });
    }
}

/// `~/.claude/projects/<slug>/<uuid>.jsonl`; long or unusual folders are
/// named differently, so the file is looked for when the slug misses.
pub fn transcript_file(config_dir: &Path, cwd: &str, uuid: &str) -> Option<PathBuf> {
    let projects = config_dir.join("projects");
    let direct = projects.join(slug_for(cwd)).join(format!("{uuid}.jsonl"));
    if direct.exists() {
        return Some(direct);
    }
    std::fs::read_dir(&projects)
        .ok()?
        .flatten()
        .map(|d| d.path().join(format!("{uuid}.jsonl")))
        .find(|p| p.exists())
}

pub fn slug_for(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Starts the harness on the worker's connection. Its functions are
/// registered at once, before anything awaits: the SDK connects in the
/// background and announces the worker once the registrations queued so far
/// are sent, and the harness rereads its catalogue on that announce, so
/// functions that came later could be left out of it until some other
/// change. Hooks, the stream proxy and the conversations it follows come up
/// in the background; the handlers wait for them.
pub fn start(iii: IIIClient, config: Config) -> Result<Arc<Worker>> {
    std::fs::create_dir_all(&config.state_dir)?;
    std::fs::create_dir_all(config.attach_dir())?;
    let worker = Worker::new(iii, config);
    register(&worker);
    if let Ok(binary) = std::fs::canonicalize(&worker.config.claude_bin) {
        worker.spawn_check(binary.to_string_lossy().into_owned());
    }
    let w = worker.clone();
    tokio::spawn(async move {
        if let Err(error) = w.boot().await {
            tracing::error!(
                error = format!("{error:#}"),
                "the Claude Code harness could not write its settings; turns that start Claude Code fail until it restarts"
            );
        }
        // Answer the Chat even so: a turn then fails with what is missing.
        w.resumed.send_replace(true);
    });
    Ok(worker)
}

impl Worker {
    /// A worker that follows nothing yet: not registered, not booted.
    pub(crate) fn new(iii: IIIClient, config: Config) -> Arc<Self> {
        let accounts = Arc::new(TmuxAccounts::new(iii.clone()));
        Self::with_accounts(iii, config, accounts)
    }

    /// [`Self::new`] with the accounts from `accounts`.
    pub(crate) fn with_accounts(
        iii: IIIClient,
        config: Config,
        accounts: Arc<dyn AccountSource>,
    ) -> Arc<Self> {
        let (resumed, _) = tokio::sync::watch::channel(false);
        Arc::new(Worker {
            iii,
            accounts,
            config,
            world: Mutex::new(World::default()),
            panes: Mutex::new(HashMap::new()),
            links: Default::default(),
            hooks_on: AtomicBool::new(false),
            stream_on: AtomicBool::new(false),
            resumed,
            boot_error: std::sync::OnceLock::new(),
            modes_seen: Mutex::default(),
            settings: std::sync::OnceLock::new(),
            save_pending: AtomicBool::new(false),
            saving: Mutex::new(()),
            grants: Default::default(),
            version_said: Mutex::new(None),
            check: Mutex::new(None),
            checking: AtomicBool::new(false),
            terminals: Mutex::default(),
            bg_base: now_ms(),
            #[cfg(test)]
            calls: Mutex::new(None),
            #[cfg(test)]
            replies: Mutex::new(Default::default()),
        })
    }

    pub(crate) async fn boot(self: &Arc<Self>) -> Result<()> {
        let config = self.config.clone();
        let changed = self.load_state().await;
        self.end_left_over().await;
        // The background items that ended while the worker was away are
        // told once an observer is known.
        let me = self.clone();
        tokio::spawn(async move { me.bg_announce(changed).await });
        // Sub-agents left running whose Claude Code process is gone.
        let mains: Vec<String> = {
            let w = self.world();
            w.sessions
                .values()
                .filter(|s| s.parent.is_none())
                .map(|s| s.session_id.clone())
                .collect()
        };
        let booted = std::time::SystemTime::now();
        for id in mains {
            let me = self.clone();
            tokio::spawn(async move { me.end_children_of_a_gone_process(&id, booted).await });
        }

        // Hooks: the dialogs as Chat cards.
        let on_hook: hooks::OnHook = {
            let w = self.clone();
            Arc::new(move |event, abort| {
                let w = w.clone();
                Box::pin(async move { w.on_hook(event, abort).await })
            })
        };
        match hooks::start_server(&config.hook_socket(), on_hook) {
            Ok(()) => {
                self.hooks_on.store(true, Ordering::SeqCst);
                tracing::info!(socket = %config.hook_socket().display(), "hooks on");
            }
            Err(error) => tracing::warn!(%error, "hooks off"),
        }

        // The stream proxy: replies token by token, and each conversation's
        // requests signed in to its Claude Code account.
        let mut proxy_env = None;
        if config.stream {
            let tap = crate::cli::stream::tap(self.clone());
            let signer: Arc<dyn crate::cli::proxy::Signer> = Arc::new(
                crate::cli::accounts::AccountSigner::new(self.clone(), self.accounts.clone()),
            );
            match crate::cli::proxy::start(
                std::net::IpAddr::from([127, 0, 0, 1]),
                config.proxy_port,
                &config.tls_dir(),
                tap,
                Some(signer),
            )
            .await
            {
                Ok(proxy) => {
                    tracing::info!(url = %proxy.url, "stream proxy on");
                    self.stream_on.store(true, Ordering::SeqCst);
                    proxy_env = Some(ProxyEnv {
                        url: proxy.url.clone(),
                        ca_crt: proxy.ca_crt.clone(),
                    });
                    // Lives as long as the worker.
                    std::mem::forget(proxy);
                }
                Err(error) => tracing::warn!(%error, "stream proxy off"),
            }
        }
        let socket = self
            .hooks_on
            .load(Ordering::SeqCst)
            .then(|| config.hook_socket());
        let settings = std::env::current_exe()
            .map_err(anyhow::Error::from)
            .and_then(|exe| {
                let mut settings = hooks::settings(
                    &exe,
                    socket.as_deref(),
                    proxy_env.as_ref(),
                    config.engine_url.as_deref(),
                );
                let _ = self.settings.set(settings.clone());
                // A session on this file is of no conversation it could name
                // either, whatever its daemon's environment says.
                let own = crate::cli::settings::own_defaults(&config, None);
                settings["env"][iii_caller_session::ENV] = json!(own.unwrap_or_default());
                hooks::write_settings(&config.settings_file(), &settings)?;
                // An agent's sub-agents never skip permission questions
                // (`delegated.rs`).
                crate::cli::delegated::restrict(&mut settings);
                settings["env"][iii_caller_session::ENV] = json!("");
                hooks::write_settings(&config.delegated_settings_file(), &settings)
            });
        self.refresh_conversation_settings();
        // Without its settings file a new session would start on stale ones
        // (another proxy or hook socket, or none): turns that start Claude
        // Code are refused, while the sessions already running are still
        // followed and their turns picked up again.
        if let Err(error) = &settings {
            let _ = self.boot_error.set(format!(
                "the harness could not write its Claude Code settings ({error:#})"
            ));
        }

        self.resume_turns().await;
        // A "Switch now" the last run stopped Claude Code for, and the
        // account in use of the conversations still running (D390).
        self.finish_switches().await;
        self.resumed.send_replace(true);
        self.spawn_loops();
        let me = self.clone();
        tokio::spawn(async move { me.in_use_after_boot().await });
        let me = self.clone();
        tokio::spawn(async move { me.sweep_conversation_settings().await });
        settings?;
        tracing::info!(claude = %config.claude_bin.display(), "the Claude Code harness is ready");
        Ok(())
    }

    /// Why Claude Code must not start (or take a prompt) for the
    /// conversation `id` now; the turn fails with it. A conversation on an
    /// account of its own needs the stream proxy: Claude Code runs signed in
    /// as that account (`folder.rs`), and the proxy keeps its requests on it
    /// while the folder does not hold it (a switch of the global account
    /// during a turn, say), so the turn fails with that account's failure
    /// (recorded on the session) rather than risk the global account's quota.
    pub fn launch_refusal(&self, id: &str) -> Option<String> {
        if let Some(error) = self.boot_error.get() {
            return Some(error.clone());
        }
        if self.stream_on.load(Ordering::SeqCst) {
            return None;
        }
        self.with(id, |s| {
            let account = s.account.as_ref().filter(|a| a.pinned())?.id.clone();
            let why = if self.config.stream {
                "is not running (see the provider-claude-code log)"
            } else {
                "is off (harness.stream: false)"
            };
            let failure = crate::cli::accounts::Failure::Account {
                message: format!(
                    "The stream proxy that signs requests for the Claude Code account \"{account}\" {why}, so the turn did not start on another account."
                ),
                account,
                unknown: false,
            };
            let reason = failure.reason();
            s.failure = Some(failure);
            Some(reason)
        })
        .flatten()
    }

    /// Before [`Worker::stop`]: each Claude Code over the stream ends, with its
    /// commands.
    pub async fn end_links(self: &Arc<Self>) {
        self.links.close();
        self.leave_all_unsent();
        self.links.end_all().await;
        // A message that came meanwhile, and how the commands of a turn ended
        // that does not go on.
        self.leave_all_unsent();
        let ids: Vec<String> = {
            let w = self.world();
            let all = w.sessions.values();
            let over_the_stream = all.filter(|s| s.way == crate::cli::link::way::Way::Stream);
            over_the_stream.map(|s| s.session_id.clone()).collect()
        };
        // The engine may be gone too, and the state is still to be saved.
        let reads = ids.iter().map(|id| self.poll_session(id));
        let _ = tokio::time::timeout(LAST_READ, futures::future::join_all(reads)).await;
    }

    /// The worker stops: the background sessions keep running; only the
    /// attach clients go. A Claude Code over the stream ends with its worker.
    pub fn stop(&self) {
        self.links.kill();
        for (_, pane) in self.panes.lock().unwrap_or_else(|p| p.into_inner()).drain() {
            pane.close();
        }
    }
}

fn register(worker: &Arc<Worker>) {
    let iii = &worker.iii;

    let w = worker.clone();
    iii.register_function(
        surface::DESCRIBE_ID,
        typed(
            RegisterFunction::new_async(move |_: Value| {
                let w = w.clone();
                async move { Ok::<Value, Error>(w.describe().await) }
            }),
            surface::DESCRIBE_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::TURN_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    w.wait_resumed().await;
                    Ok::<Value, Error>(w.on_turn(payload).await)
                }
            }),
            surface::TURN_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::CANCEL_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    w.wait_resumed().await;
                    Ok::<Value, Error>(w.on_cancel(payload).await)
                }
            }),
            surface::CANCEL_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::ANSWER_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let since = now_ms();
                    w.wait_resumed().await;
                    Ok::<Value, Error>(w.on_answer_since(payload, since).await)
                }
            }),
            surface::ANSWER_ID,
        )
        .metadata(internal()),
    );

    // Answers without waiting for the start's pick-up: the harness waits
    // for this answer under the conversation's lock, and queues the message
    // when it is late.
    let w = worker.clone();
    iii.register_function(
        surface::STEER_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move { Ok::<Value, Error>(w.on_steer(payload).await) }
            }),
            surface::STEER_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::ADOPT_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::AdoptRequest = serde_json::from_value(payload)
                        .map_err(|e| Error::Handler(format!("Not an adopt request: {e}")))?;
                    w.wait_resumed().await;
                    w.adopt(request)
                        .await
                        .map_err(|e| Error::Handler(format!("{e:#}")))
                }
            }),
            surface::ADOPT_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::MODELS_ID,
        typed(
            RegisterFunction::new_async(move |_: Value| {
                let w = w.clone();
                async move {
                    Ok::<Value, Error>(crate::cli::catalog::model_list(&w.config.config_dir))
                }
            }),
            surface::MODELS_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::COMMANDS_ID,
        typed(
            RegisterFunction::new_async(move |_: Value| {
                let w = w.clone();
                async move {
                    let env = crate::cli::config::clean_env(&w.config);
                    Ok::<Value, Error>(
                        crate::cli::catalog::command_list(
                            &w.config.config_dir,
                            &w.config.claude_bin,
                            &env,
                        )
                        .await,
                    )
                }
            }),
            surface::COMMANDS_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::ON_SESSION_DELETED_ID,
        typed(
            RegisterFunction::new_async(move |event: Value| {
                let w = w.clone();
                async move {
                    let id = event["output"]["session_id"]
                        .as_str()
                        .or_else(|| event["input"]["session_id"].as_str())
                        .or_else(|| event["session_id"].as_str())
                        .map(str::to_string);
                    if let Some(id) = id {
                        w.wait_resumed().await;
                        w.forget(&id).await;
                    }
                    Ok::<Value, Error>(Value::Null)
                }
            }),
            surface::ON_SESSION_DELETED_ID,
        )
        .metadata(internal()),
    );
    let handle = iii.observe(
        Source::function("session::on-deleted").capture([Capture::Input, Capture::Output]),
        surface::ON_SESSION_DELETED_ID,
    );
    tracing::info!(observer = %handle.id(), "observing session::on-deleted");
    std::mem::forget(handle);

    let w = worker.clone();
    iii.register_function(
        surface::SESSIONS_LIST_ID,
        typed(
            RegisterFunction::new_async(move |_: Value| {
                let w = w.clone();
                async move {
                    w.wait_resumed().await;
                    Ok::<Value, Error>(w.sessions_list())
                }
            }),
            surface::SESSIONS_LIST_ID,
        ),
    );

    register_background(worker);
    register_permissions(worker);
    register_accounts(worker);
    register_terminals(worker);
}

/// `claude-code::terminals::*` (`terminals.rs`): the sessions in the person's
/// terminals that no conversation has, for the ADE to ask about.
fn register_terminals(worker: &Arc<Worker>) {
    let iii = &worker.iii;
    let w = worker.clone();
    iii.register_function(
        surface::TERMINALS_LIST_ID,
        typed(
            RegisterFunction::new_async(move |_: Value| {
                let w = w.clone();
                async move {
                    w.wait_resumed().await;
                    w.terminals_tell()
                        .await
                        .map_err(|e| Error::Handler(format!("{e:#}")))
                }
            }),
            surface::TERMINALS_LIST_ID,
        )
        .metadata(internal()),
    );
    let w = worker.clone();
    iii.register_function(
        surface::TERMINALS_SET_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::TerminalsSetRequest = serde_json::from_value(payload)
                        .map_err(|e| Error::Handler(format!("Not a set request: {e}")))?;
                    w.wait_resumed().await;
                    w.terminals_set(request)
                        .await
                        .map_err(|e| Error::Handler(format!("{e:#}")))
                }
            }),
            surface::TERMINALS_SET_ID,
        )
        .metadata(internal()),
    );
    iii.register_function(
        surface::TERMINALS_ON_CHANGED_ID,
        typed(
            RegisterFunction::new(|event: Value| Ok::<Value, Error>(event)),
            surface::TERMINALS_ON_CHANGED_ID,
        )
        .private()
        .metadata(internal()),
    );
}

/// `claude-code::accounts::*` (harness-hub D393, D394): what the harness's
/// "Switch now" and `set_default { now }` ask of this worker. Internal, and
/// denied to agents with the rest of `claude-code::*`.
fn register_accounts(worker: &Arc<Worker>) {
    let iii = &worker.iii;
    let w = worker.clone();
    iii.register_function(
        surface::SWITCH_NOW_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::SwitchNowRequest = serde_json::from_value(payload)
                        .map_err(|e| Error::Handler(format!("Not a switch-now request: {e}")))?;
                    w.wait_resumed().await;
                    w.switch_now(request).await.map_err(|e| e.into_error())
                }
            }),
            surface::SWITCH_NOW_ID,
        )
        .metadata(internal()),
    );
    let w = worker.clone();
    iii.register_function(
        surface::STOP_HOLDERS_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::StopHoldersRequest = serde_json::from_value(payload)
                        .map_err(|e| Error::Handler(format!("Not a stop-holders request: {e}")))?;
                    w.wait_resumed().await;
                    w.stop_holders(request).await.map_err(|e| e.into_error())
                }
            }),
            surface::STOP_HOLDERS_ID,
        )
        .metadata(internal()),
    );
}

/// `claude-code::background::*` (H26): the conversations' background shells
/// and monitors, and the event of their changes. Internal, as acp-client's
/// were; `on-changed` only this worker may call (`private`), anyone may
/// observe.
/// `claude-code::permissions::*` (permission-requests §7).
fn register_permissions(worker: &Arc<Worker>) {
    let iii = &worker.iii;
    let w = worker.clone();
    iii.register_function(
        surface::PERMISSIONS_LIST_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::PermissionsListRequest = serde_json::from_value(payload)
                        .map_err(|e| Error::Handler(format!("Not a list request: {e}")))?;
                    w.wait_resumed().await;
                    if let Some(owner) = w.rules_owner(&request.session_id) {
                        w.settle_skip_seen(&owner).await;
                    }
                    w.permissions_list(&request.session_id)
                }
            }),
            surface::PERMISSIONS_LIST_ID,
        )
        .metadata(internal()),
    );
    let w = worker.clone();
    iii.register_function(
        surface::PERMISSIONS_CHECK_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::PermissionsCheckRequest = serde_json::from_value(payload)
                        .map_err(|e| Error::Handler(format!("Not a check request: {e}")))?;
                    crate::cli::check::answer(w, request).await
                }
            }),
            surface::PERMISSIONS_CHECK_ID,
        )
        .metadata(internal()),
    );
    let w = worker.clone();
    iii.register_function(
        surface::PERMISSIONS_REMOVE_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::PermissionsRemoveRequest =
                        serde_json::from_value(payload)
                            .map_err(|e| Error::Handler(format!("Not a remove request: {e}")))?;
                    w.wait_resumed().await;
                    w.permissions_remove(&request.session_id, &request.id).await
                }
            }),
            surface::PERMISSIONS_REMOVE_ID,
        )
        .metadata(internal()),
    );
    let w = worker.clone();
    iii.register_function(
        surface::PERMISSIONS_RETRY_RELAY_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::RetryRelayRequest = serde_json::from_value(payload)
                        .map_err(|e| Error::Handler(format!("Not a retry request: {e}")))?;
                    w.wait_resumed().await;
                    w.retry_relay(&request.session_id, &request.question_id)
                        .await
                }
            }),
            surface::PERMISSIONS_RETRY_RELAY_ID,
        )
        .metadata(internal()),
    );
    let w = worker.clone();
    iii.register_function(
        surface::INBOX_GET_ID,
        typed(
            RegisterFunction::new_async(move |_: Value| {
                let w = w.clone();
                async move { w.inbox_get().await }
            }),
            surface::INBOX_GET_ID,
        )
        .metadata(internal()),
    );
    let w = worker.clone();
    iii.register_function(
        surface::INBOX_SET_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::InboxSetRequest = serde_json::from_value(payload)
                        .map_err(|e| Error::Handler(format!("Not a set request: {e}")))?;
                    w.inbox_set(request.always).await
                }
            }),
            surface::INBOX_SET_ID,
        )
        .metadata(internal()),
    );
}

fn register_background(worker: &Arc<Worker>) {
    let iii = &worker.iii;
    let w = worker.clone();
    iii.register_function(
        surface::TERMINAL_NEEDS_ID,
        typed(
            RegisterFunction::new(move |payload: Value| {
                let request: surface::NeedsRequest = serde_json::from_value(payload)
                    .map_err(|e| Error::Handler(format!("Not a list request: {e}")))?;
                Ok::<Value, Error>(w.needs_list(&request))
            }),
            surface::TERMINAL_NEEDS_ID,
        )
        .metadata(internal()),
    );

    iii.register_function(
        surface::BACKGROUND_ON_CHANGED_ID,
        typed(
            RegisterFunction::new(|event: Value| Ok::<Value, Error>(event)),
            surface::BACKGROUND_ON_CHANGED_ID,
        )
        .private()
        .metadata(internal()),
    );

    iii.register_function(
        surface::PERMISSIONS_ON_CHANGED_ID,
        typed(
            RegisterFunction::new(|event: Value| Ok::<Value, Error>(event)),
            surface::PERMISSIONS_ON_CHANGED_ID,
        )
        .private()
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::BACKGROUND_LIST_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::BackgroundListRequest =
                        serde_json::from_value(payload)
                            .map_err(|e| Error::Handler(format!("Not a list request: {e}")))?;
                    w.wait_resumed().await;
                    Ok::<Value, Error>(w.bg_list(request))
                }
            }),
            surface::BACKGROUND_LIST_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::BACKGROUND_READ_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::BackgroundReadRequest =
                        serde_json::from_value(payload)
                            .map_err(|e| Error::Handler(format!("Not a read request: {e}")))?;
                    w.wait_resumed().await;
                    w.bg_read(request).await.map_err(Error::Handler)
                }
            }),
            surface::BACKGROUND_READ_ID,
        )
        .metadata(internal()),
    );

    let w = worker.clone();
    iii.register_function(
        surface::BACKGROUND_STOP_ID,
        typed(
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let request: surface::BackgroundStopRequest =
                        serde_json::from_value(payload)
                            .map_err(|e| Error::Handler(format!("Not a stop request: {e}")))?;
                    w.wait_resumed().await;
                    w.bg_stop(request).await.map_err(Error::Handler)
                }
            }),
            surface::BACKGROUND_STOP_ID,
        )
        .metadata(internal()),
    );
}

/// A function with its description and schemas from the harness's surface
/// catalogue ([`surface`]).
fn typed(function: RegisterFunction, id: &str) -> RegisterFunction {
    let spec = surface::register_spec(id);
    let schema = |root| serde_json::to_value(root).expect("a schema serializes");
    function
        .description(spec.description)
        .request_format(schema(&spec.request_schema))
        .response_format(schema(&spec.response_schema))
}

impl Worker {
    pub(crate) fn sessions_list(&self) -> Value {
        let w = self.world();
        let sessions = w
            .sessions
            .values()
            .filter(|s| s.parent.is_none())
            .map(|s| SessionRow {
                session_id: s.session_id.clone(),
                cwd: s.cwd.clone(),
                background_id: s.bg.clone(),
                claude_session_id: s.claude_session_id.clone(),
                running: self.pane(&s.session_id).is_some(),
                turn_id: s.turn_id(),
                attach: s.bg.as_ref().map(|bg| {
                    let env_dir = self.config.on(s.config_dir.as_deref()).config_dir_env;
                    crate::cli::folder::attach_command(env_dir.as_deref(), bg)
                }),
                sub_agents: s
                    .children
                    .iter()
                    .filter(|(_, cid)| w.sessions.get(cid).is_some_and(|c| c.ready && !c.done))
                    .count() as u32,
                commands: s.background.live_labels().len() as u32,
            })
            .collect();
        serde_json::to_value(SessionList { sessions }).unwrap_or_default()
    }

    pub fn now(&self) -> u64 {
        now_ms()
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;

    /// A worker on `state_dir`, never connected and never booted.
    pub fn worker(state_dir: &Path) -> Arc<Worker> {
        let config = Config {
            claude_bin: state_dir.join("claude"),
            claude_args: Vec::new(),
            config_dir: state_dir.join("claude-config"),
            config_dir_env: None,
            state_dir: state_dir.to_path_buf(),
            stream: true,
            proxy_port: 0,
            compact: false,
            debug: false,
            others_content: Vec::new(),
            engine_url: None,
            connection: Default::default(),
        };
        Worker::new(IIIClient::new("ws://127.0.0.1:9"), config)
    }

    /// From now on `w`'s engine calls are kept, each answered `{}`.
    pub fn record_calls(w: &Worker) {
        *w.calls.lock().unwrap() = Some(Vec::new());
    }

    /// From now on `w`'s recorded calls to `function` answer `reply(payload)`
    /// (an answer with `__error` fails the call with it; one with
    /// `__wait_ms` comes that much later, and is then recorded as a call to
    /// `<function>#answered`).
    pub fn reply(
        w: &Worker,
        function: &str,
        reply: impl Fn(&Value) -> Value + Send + Sync + 'static,
    ) {
        w.replies
            .lock()
            .unwrap()
            .insert(function.to_string(), Arc::new(reply));
    }

    /// The engine calls `w` made since [`record_calls`].
    pub fn calls(w: &Worker) -> Vec<(String, Value)> {
        w.calls.lock().unwrap().clone().unwrap_or_default()
    }

    /// The notices `w` wrote into the Chat since [`record_calls`].
    pub fn notices(w: &Worker) -> Vec<String> {
        calls(w)
            .into_iter()
            .filter(|(function, payload)| {
                function == "session::append" && payload["custom"]["custom_type"] == "notice"
            })
            .filter_map(|(_, payload)| {
                payload["custom"]["data"]["message"]
                    .as_str()
                    .map(str::to_string)
            })
            .collect()
    }

    /// The turns `w` reported ended since [`record_calls`], with their status.
    pub fn turn_reports(w: &Worker) -> Vec<(String, String)> {
        calls(w)
            .into_iter()
            .filter(|(function, _)| function == "harness::turn::report")
            .map(|(_, payload)| {
                (
                    payload["turn_id"].as_str().unwrap_or_default().to_string(),
                    payload["status"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::worker;
    use super::*;
    use crate::cli::accounts::{ACCOUNT_UNAVAILABLE_CODE, Failure, SessAccount};

    // Prevents: a write that "Switch now" waited for, failed, leaving the
    // save due with no writer (PR #2476 review): every later save returned
    // at once, and nothing reached the disk until the worker stopped. A
    // writer tries again, and a later change is written once the disk
    // takes it.
    #[tokio::test]
    async fn a_failed_save_now_leaves_a_writer_that_tries_again() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        w.world()
            .sessions
            .insert("c1".into(), crate::cli::sess::Sess::new("c1", "/w"));
        let file = w.config.state_file();
        let blocked = file.with_extension("json.tmp");
        std::fs::create_dir_all(&blocked).unwrap();
        assert!(w.save_now().await.is_err());
        // The disk takes it again; a change made after that is saved as
        // any is, with no other save_now.
        std::fs::remove_dir(&blocked).unwrap();
        w.with("c1", |s| {
            s.claude_session_id = Some("0b1c2d3e-0000-4000-8000-000000000000".into())
        });
        w.save_state();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let saved = std::fs::read_to_string(&file).unwrap_or_default();
            if saved.contains("0b1c2d3e-0000-4000-8000-000000000000") {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "never saved: {saved}");
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    // Prevents: a message sent into a turn that the worker typed, then
    // restarted (a deploy) before Claude Code ran it, shown twice: Claude
    // Code runs it as its next prompt, and a worker that forgot it took it
    // for a prompt typed in the terminal (a second row, a second turn).
    #[tokio::test]
    async fn a_message_on_its_way_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = "/home/me/app";
        let uuid = "11111111-2222-3333-4444-555555555555";
        let projects = dir
            .path()
            .join("claude-config/projects")
            .join(slug_for(cwd));
        std::fs::create_dir_all(&projects).unwrap();
        let transcript = projects.join(format!("{uuid}.jsonl"));
        let before = "{\"type\":\"user\",\"uuid\":\"u0\",\"message\":{\"role\":\"user\",\"content\":\"read the files\"}}\n";
        std::fs::write(&transcript, before).unwrap();

        let w = worker(dir.path());
        let mut s = Sess::new("s1", cwd);
        s.claude_session_id = Some(uuid.into());
        s.started = true;
        s.offset = before.len() as u64;
        for (entry, text) in [
            ("e1", Some("end with BANANA")),
            // With a joiner, as a version before this one saved it.
            ("e2", Some("taken while away 👩\u{200d}🚀")),
            ("e3", None),
        ] {
            s.steers.push(crate::cli::sess::Steer {
                entry_id: entry.into(),
                turn_id: "t1".into(),
                text: text.map(str::to_string),
                typed: None,
                held: false,
            });
        }
        w.world().sessions.insert("s1".into(), s);
        w.save_pending.store(true, Ordering::SeqCst);
        w.write_state();
        // While the worker is away, Claude Code takes one of them.
        let away = "{\"type\":\"attachment\",\"uuid\":\"a1\",\"attachment\":{\"type\":\"queued_command\",\"prompt\":\"taken while away 👩\u{200d}🚀\",\"commandMode\":\"prompt\"}}\n";
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&transcript)
            .unwrap();
        std::io::Write::write_all(&mut file, away.as_bytes()).unwrap();

        let again = worker(dir.path());
        again.load_state().await;
        let left = |w: &Worker| -> Vec<String> {
            w.with("s1", |s| {
                s.steers.iter().map(|p| p.entry_id.clone()).collect()
            })
            .unwrap()
        };
        // The one taken while away is gone; the untyped one stays for the
        // start to say it was lost.
        assert_eq!(left(&again), ["e1", "e3"]);
        // The start (the harness runs no turn here: its answers are `{}`).
        super::tests_support::record_calls(&again);
        again.resume_turns().await;
        assert_eq!(left(&again), ["e1"]);
        assert_eq!(
            super::tests_support::notices(&again),
            [crate::cli::steer::LOST]
        );
        // Then Claude Code's next prompt is the typed one: the Chat has it.
        again.with("s1", |s| {
            let mut turn = crate::cli::sess::Turn::new("t1", 1);
            turn.prompt_seen = true;
            s.turn = Some(turn);
        });
        assert_eq!(again.on_steered_prompt("s1", "end with BANANA").await, None);
        assert!(again.with("s1", |s| s.external.is_empty()).unwrap());
    }

    #[tokio::test]
    async fn the_settings_file_carries_the_engine_address() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            stream: false,
            engine_url: Some("ws://127.0.0.1:2".into()),
            connection: Default::default(),
            ..worker(dir.path()).config.clone()
        };
        let w = Worker::new(IIIClient::new("ws://127.0.0.1:9"), config);
        super::tests_support::record_calls(&w);
        w.boot().await.unwrap();
        let settings = std::fs::read(w.config.settings_file()).unwrap();
        let settings: Value = serde_json::from_slice(&settings).unwrap();
        assert_eq!(settings["env"]["III_URL"], "ws://127.0.0.1:2");
    }

    fn add(w: &Worker, id: &str, account: Option<(&str, &str)>) {
        let mut s = Sess::new(id, "/tmp");
        s.account = account.map(|(id, source)| SessAccount {
            id: id.into(),
            source: source.into(),
        });
        w.world().sessions.insert(id.into(), s);
    }

    fn saved_ids(w: &Worker) -> Vec<String> {
        let raw = std::fs::read(w.config.state_file()).unwrap();
        let saved: SavedState = serde_json::from_slice(&raw).unwrap();
        let mut ids: Vec<String> = saved.sessions.into_iter().map(|s| s.session_id).collect();
        ids.sort();
        ids
    }

    #[tokio::test]
    async fn only_confirmed_children_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        add(&w, "main", None);
        for (agent, ready) in [("confirmed", true), ("pending", false)] {
            let cid = format!("main_{agent}");
            let mut c = Sess::new(&cid, "/tmp");
            c.parent = Some("main".into());
            c.ready = ready;
            let mut world = w.world();
            world.sessions.insert(cid.clone(), c);
            let main = world.sessions.get_mut("main").unwrap();
            main.children.push((agent.into(), cid));
        }
        let saved = w.snapshot();
        let children: Vec<&str> = saved.sessions[0]
            .children
            .iter()
            .map(|c| c.agent_id.as_str())
            .collect();
        assert_eq!(children, ["confirmed"]);
    }

    // Sessions start their write chain on the runtime.
    #[tokio::test]
    async fn a_pinned_account_without_the_stream_proxy_refuses_the_turn() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        add(&w, "pinned", Some(("work", "session")));
        add(&w, "global", Some(("default", "global")));
        add(&w, "none", None);

        let reason = w.launch_refusal("pinned").expect("refused");
        assert!(reason.contains("\"work\""));
        let failure = w.with("pinned", |s| s.failure.clone()).flatten().unwrap();
        assert_eq!(failure.code(), ACCOUNT_UNAVAILABLE_CODE);
        assert!(
            matches!(failure, Failure::Account { ref account, unknown: false, .. } if account == "work")
        );
        // The global account, or none, runs as Claude Code sends it.
        assert!(w.launch_refusal("global").is_none());
        assert!(w.launch_refusal("none").is_none());
        assert!(w.with("global", |s| s.failure.is_none()).unwrap());

        // With the proxy up, the pinned account is signed.
        w.with("pinned", |s| s.failure = None);
        w.stream_on.store(true, Ordering::SeqCst);
        assert!(w.launch_refusal("pinned").is_none());
        assert!(w.with("pinned", |s| s.failure.is_none()).unwrap());
    }

    #[tokio::test]
    async fn a_boot_without_settings_refuses_every_start() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        w.stream_on.store(true, Ordering::SeqCst);
        add(&w, "global", Some(("default", "global")));
        w.boot_error.set("no settings".into()).unwrap();
        assert_eq!(w.launch_refusal("global").as_deref(), Some("no settings"));
    }

    #[tokio::test]
    async fn describe_claims_accounts_with_the_proxy_off_too() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let accounts =
            async |w: &Arc<Worker>| w.describe().await["capabilities"]["accounts"] == true;
        // The proxy off: the harness still names each turn's account, so a
        // pinned one is refused instead of running on the global sign-in.
        assert!(!w.stream_on.load(Ordering::SeqCst));
        assert!(accounts(&w).await);
        w.stream_on.store(true, Ordering::SeqCst);
        assert!(accounts(&w).await);
    }

    // Prevents: an agent's sub-agent refused here although this worker runs
    // it clamped, or started on a worker that would not clamp it (H32: the
    // harness delegates only to a harness that declares both).
    #[tokio::test]
    async fn describe_declares_delegation_with_permission_cards() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let capabilities = w.describe().await["capabilities"].clone();
        assert_eq!(capabilities["delegation"], true, "{capabilities}");
        assert_eq!(capabilities["permissions"], true, "{capabilities}");
    }

    // Prevents: the Chat leaving a file's place out of the words for an agent
    // that reads its name there.
    #[tokio::test]
    async fn describe_declares_that_a_files_token_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let capabilities = worker(dir.path()).describe().await["capabilities"].clone();
        assert_eq!(capabilities["attachment_mentions"], true, "{capabilities}");
    }

    // Prevents: every Claude Code conversation refusing the Chat's /compact
    // ("Claude Code does not support /compact.") because a config.yaml that
    // never mentions `compact` left the capability off.
    #[tokio::test]
    async fn describe_declares_compact_unless_the_config_turns_it_off() {
        let dir = tempfile::tempdir().unwrap();
        let declared = |extra: &str| {
            let yaml = format!(
                "harness:\n  claude: {}\n  state_dir: {}\n{extra}",
                dir.path().join("claude").display(),
                dir.path().display()
            );
            let file = crate::cli::config::FileConfig::parse(&yaml).unwrap();
            let config = Config::from_file(&file.harness.unwrap()).unwrap().unwrap();
            Worker::new(IIIClient::new("ws://127.0.0.1:9"), config)
        };
        let on = declared("").describe().await["capabilities"]["compact"].clone();
        assert_eq!(on, true);
        let off =
            declared("  compact: false\n").describe().await["capabilities"]["compact"].clone();
        assert_eq!(off, false);
    }

    #[tokio::test]
    async fn a_stream_turned_off_names_the_switch_in_the_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = worker(dir.path()).config.clone();
        config.stream = false;
        let w = Worker::new(IIIClient::new("ws://127.0.0.1:9"), config);
        add(&w, "pinned", Some(("work", "session")));
        let reason = w.launch_refusal("pinned").expect("refused");
        assert!(reason.contains("harness.stream: false"), "{reason}");
    }

    #[tokio::test]
    async fn a_failed_save_stays_due_for_the_next_try() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let file = w.config.state_file();
        let tmp = file.with_extension("json.tmp");
        // A folder where the temporary file goes: every write fails.
        std::fs::create_dir(&tmp).unwrap();
        add(&w, "a", None);
        w.save_pending.store(true, Ordering::SeqCst);
        assert!(w.write_state(), "the failed writer owns the retry");
        assert!(w.save_pending.load(Ordering::SeqCst) && !file.exists());
        // The next try takes a new snapshot: a change made meanwhile is in it.
        add(&w, "b", None);
        // The stop's flush tries again.
        std::fs::remove_dir(&tmp).unwrap();
        w.flush_state().await;
        assert_eq!(saved_ids(&w), ["a", "b"]);
        assert!(!w.save_pending.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_delayed_save_that_fails_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let file = w.config.state_file();
        let tmp = file.with_extension("json.tmp");
        std::fs::create_dir(&tmp).unwrap();
        add(&w, "a", None);
        w.save_state();
        sleep_ms(SAVE_DELAY_MS + 200).await;
        assert!(!file.exists() && w.save_pending.load(Ordering::SeqCst));
        // Storage is back: the retry lands without another change.
        std::fs::remove_dir(&tmp).unwrap();
        for _ in 0..50 {
            if file.exists() {
                break;
            }
            sleep_ms(100).await;
        }
        assert_eq!(saved_ids(&w), ["a"]);
        assert!(!w.save_pending.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn one_writer_at_a_time_through_the_rename() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        add(&w, "a", None);
        w.save_pending.store(true, Ordering::SeqCst);
        let file = w.config.state_file();
        let tmp = file.with_extension("json.tmp");

        let writing = w.saving.lock().unwrap();
        let other = {
            let w = w.clone();
            std::thread::spawn(move || w.write_state())
        };
        std::thread::sleep(Duration::from_millis(100));
        // The second writer waits: it neither truncates the temporary file
        // nor publishes anything while the first holds the lock.
        assert!(!tmp.exists() && !file.exists());
        // A change while a save waits is still in it (the flag stays set).
        add(&w, "b", None);
        drop(writing);
        other.join().unwrap();
        assert_eq!(saved_ids(&w), ["a", "b"]);
        assert!(!tmp.exists());
        assert!(!w.save_pending.load(Ordering::SeqCst));
    }

    /// A worker whose tmux lists `work` (global), `personal` and `old`
    /// (signed out), each with a folder under `accounts/` in `state_dir`.
    fn worker_with_accounts(state_dir: &Path, global: &'static str) -> Arc<Worker> {
        use crate::accounts::TmuxAccounts;
        use crate::accounts::testing::FakeEngine;
        let root = state_dir.join("accounts");
        let engine = FakeEngine::new(move |function_id, _| match function_id {
            crate::accounts::ACCOUNTS_LIST_FN => {
                let accounts: Vec<Value> = ["work", "personal", "old"]
                    .iter()
                    .map(|id| json!({ "id": id, "dir": root.join(id), "signed_in": *id != "old" }))
                    .collect();
                Ok(json!({ "global": global, "accounts": accounts }))
            }
            other => panic!("unexpected call {other}"),
        });
        let config = worker(state_dir).config.clone();
        Worker::with_accounts(
            IIIClient::new("ws://127.0.0.1:9"),
            config,
            Arc::new(TmuxAccounts::new(engine)),
        )
    }

    #[tokio::test]
    async fn a_conversation_runs_in_the_folder_of_its_account() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker_with_accounts(dir.path(), "work");
        add(&w, "pinned", Some(("personal", "project")));
        add(&w, "global", Some(("work", "global")));
        add(&w, "on-the-global", Some(("work", "session")));
        add(&w, "none", None);
        add(&w, "gone", Some(("nobody", "project")));
        add(&w, "signed-out", Some(("old", "session")));

        // Pinned to an account that is not the global one: its folder.
        assert_eq!(
            w.account_folder("pinned").await.unwrap(),
            Some(dir.path().join("accounts/personal"))
        );
        // The global account, a pin to the account global now, or none: the
        // worker's own folder (~/.claude here).
        assert_eq!(w.account_folder("global").await.unwrap(), None);
        assert_eq!(w.account_folder("on-the-global").await.unwrap(), None);
        assert_eq!(w.account_folder("none").await.unwrap(), None);
        // An account tmux does not know, or one signed out: the account's
        // failure, for the turn that asked to fail on (its card, as
        // before); the lookup itself writes nothing on the session.
        let failure = w.account_folder("gone").await.unwrap_err();
        assert!(failure.reason().contains("\"nobody\""), "{failure:?}");
        assert_eq!(failure.code(), crate::cli::accounts::UNKNOWN_ACCOUNT_CODE);
        let failure = w.account_folder("signed-out").await.unwrap_err();
        assert!(
            matches!(failure, Failure::Account { ref account, unknown: false, .. } if account == "old")
        );
        for id in ["gone", "signed-out"] {
            assert_eq!(w.with(id, |s| s.failure.clone()).flatten(), None);
        }

        // The account `pinned` runs on became global: the slot now.
        let w = worker_with_accounts(dir.path(), "personal");
        add(&w, "pinned", Some(("personal", "project")));
        add(&w, "on-the-old-global", Some(("work", "session")));
        assert_eq!(w.account_folder("pinned").await.unwrap(), None);
        assert_eq!(
            w.account_folder("on-the-old-global").await.unwrap(),
            Some(dir.path().join("accounts/work"))
        );
    }

    #[tokio::test]
    async fn the_transcript_is_read_in_the_conversations_folder() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        add(&w, "a", None);
        w.with("a", |s| s.claude_session_id = Some("u1".into()));
        let in_folder = |folder: &Path| {
            let file = folder
                .join("projects")
                .join(slug_for("/tmp"))
                .join("u1.jsonl");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "{}\n").unwrap();
            file
        };
        let own = in_folder(&w.config.config_dir);
        assert_eq!(w.jsonl_path("a"), Some(own));
        let work = dir.path().join("accounts/work");
        w.with("a", |s| s.config_dir = Some(work.clone()));
        // Not there yet: none, never the other folder's.
        assert_eq!(w.jsonl_path("a"), None);
        let moved = in_folder(&work);
        assert_eq!(w.jsonl_path("a"), Some(moved));
        assert_eq!(w.claude_config("a").config_dir_env, Some(work));
    }

    #[tokio::test]
    async fn the_folder_of_each_conversation_is_saved_and_restored() {
        use crate::cli::sess::{LAUNCH_VERSION, Launch};
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let work = dir.path().join("accounts/work");
        add(&w, "pinned", Some(("work", "project")));
        add(&w, "global", None);
        w.with("pinned", |s| {
            s.config_dir = Some(work.clone());
            s.bg = Some("ab12cd34".into());
            s.launch = Some(Launch {
                version: LAUNCH_VERSION,
                hooks: true,
                stream: true,
                model: None,
                effort: None,
                config_dir: Some(work.clone()),
                skip_permissions: None,
                skip_seen: None,
                mode_reset: false,
                waits_ms: None,
                own_settings: true,
                limited: false,
                auto_compact: None,
                engine_url: None,
            });
        });
        w.save_state();
        w.flush_state().await;
        let raw: Value =
            serde_json::from_slice(&std::fs::read(w.config.state_file()).unwrap()).unwrap();
        let rows = raw["sessions"].as_array().unwrap();
        let row = |id: &str| rows.iter().find(|r| r["session_id"] == id).unwrap().clone();
        assert_eq!(row("pinned")["config_dir"], json!(work));
        assert_eq!(row("pinned")["launch"]["config_dir"], json!(work));
        // The worker's own folder is no key at all, as before.
        assert!(row("global").get("config_dir").is_none());

        // A restart finds each session in its folder's daemon again.
        let again = worker(dir.path());
        again.load_state().await;
        assert_eq!(
            again.with("pinned", |s| s.config_dir.clone()).flatten(),
            Some(work.clone())
        );
        assert_eq!(
            again
                .with("pinned", |s| s
                    .launch
                    .as_ref()
                    .and_then(|l| l.config_dir.clone()))
                .flatten(),
            Some(work.clone())
        );
        assert_eq!(
            again.claude_config("pinned").config_dir_env,
            Some(work.clone())
        );
        assert_eq!(
            again.with("global", |s| s.config_dir.clone()).flatten(),
            None
        );
        let listed = again.sessions_list();
        let attach = listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["session_id"] == "pinned")
            .unwrap()["attach"]
            .clone();
        assert_eq!(
            attach,
            json!(format!(
                "env CLAUDE_CONFIG_DIR={} claude attach ab12cd34",
                work.display()
            ))
        );
    }

    #[tokio::test]
    async fn stopping_writes_the_save_still_due_and_only_that() {
        let dir = tempfile::tempdir().unwrap();
        let w = worker(dir.path());
        let file = w.config.state_file();
        // Nothing due: nothing written (a stop during the boot would
        // otherwise replace the saved conversations with none).
        add(&w, "a", None);
        w.flush_state().await;
        assert!(!file.exists());
        // A save waiting out its delay is written at once.
        w.save_state();
        w.flush_state().await;
        assert_eq!(saved_ids(&w), ["a"]);
        // The delayed save then finds nothing due.
        add(&w, "late", None);
        sleep_ms(700).await;
        assert_eq!(saved_ids(&w), ["a"]);
    }
}
