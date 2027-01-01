//! Which way a conversation runs, and the start of its Claude Code over the
//! stream: `Worker::ensure_claude_for` hands over here once it knows the
//! account and holds the launch's lock.

use super::args::{Options, Session};
use super::open::Open;
use super::own_skills::{Places, brings_one, content};
use super::process::{self, Launch as Program, NotStarted, Running};
use super::servers;
use super::way::{Next, Way, next};
use crate::cli::accounts;
use crate::cli::attachments::MessageText;
use crate::cli::config::clean_env;
use crate::cli::in_use::{Ended, Holds, ended_words, moved};
use crate::cli::sess::{LAUNCH_VERSION, Launch, Want};
use crate::cli::turns::{EnsureError, Held, Owner, SignInRestart};
use crate::cli::worker::Worker;
use crate::cli::{bg, delegated, limited, skip, window};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

/// How long Claude Code may take to get ready. It connects to MCP servers
/// meanwhile.
const READY: Duration = Duration::from_secs(60);

/// Why nothing starts any more. The next worker goes on (`again.rs`).
const STOPS: &str = "the worker is stopping";

const MODE: &str = "--permission-mode";

/// What a start is for, and where.
pub(crate) struct Start<'a> {
    pub want: &'a Want,
    pub owner: Owner<'a>,
    /// The turn it is for.
    pub asking: Option<&'a str>,
    /// The turn runs again after a sign-in error.
    pub restart: Option<&'a SignInRestart>,
    /// The folder of the account (`None`: the worker's own), and which it is.
    pub folder: Option<PathBuf>,
    pub account: Option<String>,
    /// The account a `restart` starts on, for its words.
    pub label: Option<String>,
}

impl Worker {
    /// The way the conversation runs from here on. When the setting changed,
    /// the Claude Code of the old way ended.
    pub(crate) async fn settle_way(self: &Arc<Self>, id: &str) -> Way {
        // One that began outside the Chat: its first start here is a background
        // one, which copies a session that is open in a terminal and leaves the
        // person's own process alone (`adopt.rs`). It moves over after that.
        if self.with(id, |s| s.outside) == Some(true) {
            return Way::Background;
        }
        // The person has the session open in a terminal as well, and two would
        // write into it. A background start goes on in a copy, and says so; the
        // message after that moves the copy over.
        if self.beside_the_chat(id).is_some() {
            let way = self.with(id, |s| s.way).unwrap_or_default();
            if way == Way::Background {
                return way;
            }
            if !self.at_work(id, way).await {
                self.end_link(id).await;
                self.with(id, |s| s.way = Way::Background);
                self.save_state();
                return Way::Background;
            }
        }
        let setting = self.config.connection;
        let ran = self.with(id, |s| s.started.then_some(s.way)).flatten();
        let at_work = match ran {
            Some(ran) if ran != setting => self.at_work(id, ran).await,
            _ => false,
        };
        let way = match next(setting, ran, at_work) {
            Next::Stay(way) => way,
            Next::Held(way) => {
                tracing::info!(session = %id, ?way, "harness.connection changed: the conversation moves over once nothing runs in it");
                way
            }
            Next::Move(way) => match ran {
                Some(Way::Background) if !self.let_background_go(id).await => Way::Background,
                _ => {
                    self.end_link(id).await;
                    way
                }
            },
        };
        if self.with(id, |s| std::mem::replace(&mut s.way, way) != way) == Some(true) {
            self.save_state();
        }
        way
    }

    /// Whether something runs in the conversation that would end with its
    /// Claude Code.
    async fn at_work(&self, id: &str, way: Way) -> bool {
        let waits = self.with(id, |s| {
            !s.asks.is_empty()
                || crate::cli::message::waits(s)
                || !s.background.live_labels().is_empty()
        });
        if waits == Some(true) || self.running_subagents(id) > 0 {
            return true;
        }
        match way {
            Way::Stream => self.links.get(id).is_some_and(|open| open.at_work()),
            Way::Background => match self.with(id, |s| s.bg.clone()).flatten() {
                Some(bg) => self.claude_busy(&self.claude_config(id), &bg).await,
                None => false,
            },
        }
    }

    /// Stops the conversation's background session and has its daemon forget
    /// it: Claude Code opens a session only once. False when it may still run.
    async fn let_background_go(self: &Arc<Self>, id: &str) -> bool {
        let Some(session) = self.with(id, |s| s.bg.clone()).flatten() else {
            return true;
        };
        let config = self.claude_config(id);
        if let Err(error) = bg::stop(&config, &session).await {
            tracing::info!(session = %id, %error, "stopping the background session failed");
        }
        if let Err(error) = self.ended_in(&config, &session).await {
            tracing::warn!(session = %id, %error, "the conversation stays a background session");
            return false;
        }
        self.set_pane(id, None);
        self.forget_bg(id, &config, &session, None).await;
        self.with(id, |s| {
            s.bg = None;
            // Its prompt is gone, with a stopped message that stood there.
            s.pasted = None;
            s.typed = None;
        });
        true
    }

    /// Ends the Claude Code the conversation talks to, if it does.
    pub(crate) async fn end_link(&self, id: &str) {
        if let Some(open) = self.links.get(id) {
            open.end().await;
            self.links.drop_ended(id, &open);
        }
    }

    /// Stops what runs in the conversation; one that does not answer that ends.
    /// False when it does not run over the stream.
    pub(crate) fn stop_link(&self, id: &str) -> bool {
        let Some(open) = self.links.get(id) else {
            return false;
        };
        let (id, stop) = (id.to_string(), open.stop());
        tokio::spawn(async move {
            let Err(failed) = stop.await else {
                return;
            };
            let kind = failed.kind();
            // One that says no, or nothing, may be through with it already,
            // and at the next message.
            if open.stopping() {
                tracing::warn!(session = %id, kind, "Claude Code did not take the Stop: it ends");
                open.end().await;
            } else {
                tracing::info!(session = %id, kind, "nothing to stop");
            }
        });
        true
    }

    /// Starts Claude Code over the stream, unless it runs as the turn wants
    /// it. Answers as [`Worker::ensure_claude_for`].
    pub(crate) async fn ensure_link(
        self: &Arc<Self>,
        id: &str,
        start: Start<'_>,
    ) -> Result<bool, EnsureError> {
        let Some((session, launch, cwd, old_folder, delegated, limits)) = self.with(id, |s| {
            (
                s.claude_session_id.clone().filter(|_| s.started),
                s.launch.clone(),
                PathBuf::from(&s.cwd),
                s.config_dir.clone(),
                s.delegated,
                s.limited,
            )
        }) else {
            return Err(EnsureError::Failed("conversation gone".into()));
        };
        // Its Claude Code may still be ending, and none outlives the worker.
        if self.links.closed() {
            return Err(EnsureError::Failed(STOPS.into()));
        }
        // Neither runs without permission questions, whatever the turn says.
        let asks = delegated || limits;
        if limits && let Some(why) = self.limits_unheld().await {
            return Err(EnsureError::Failed(why.into()));
        }
        let target = self.config.on(start.folder.as_deref());
        let skipping = start.want.skip_permissions == Some(true) && !asks;
        let before =
            |field: fn(&Launch) -> &Option<String>| launch.as_ref().and_then(|l| field(l).clone());
        let model = start.want.model.clone().or_else(|| before(|l| &l.model));
        let effort = start.want.effort.clone().or_else(|| before(|l| &l.effort));
        let moving = old_folder != start.folder;
        let open = self.links.get(id);
        if let Some(open) = open.as_ref().filter(|open| !open.ending()) {
            // Started before the conversation had limits (`limited.rs`).
            let fits_limits = !limits || launch.as_ref().is_some_and(|l| l.limited);
            let runs = launch.as_ref().filter(|l| {
                !moving
                    && fits_limits
                    && start.restart.is_none()
                    && !l.mode_reset
                    && window::fits(start.want.auto_compact, launch.as_ref())
                    && skip::fits(
                        start.want.skip_permissions,
                        launch.as_ref(),
                        asks,
                        &self.config.claude_args,
                    )
            });
            let fits = match runs {
                Some(l) if l.model == model && l.effort == effort => true,
                // A turn of its own ends on the model it began with.
                Some(l) if l.model == model || !open.at_work() => {
                    let (model, effort) = (model.as_deref(), effort.as_deref());
                    self.change_options(id, open, l, model, effort).await
                }
                _ => false,
            };
            if fits {
                self.with(id, |s| s.restart_held_told = false);
                self.tell_move_dropped(id).await;
                return Ok(false);
            }
            let sub_agents = self.running_subagents(id);
            if sub_agents > 0 || open.at_work() {
                if start.restart.is_some() {
                    return Err(EnsureError::SignInHeld(Held::AtWork));
                }
                if !fits_limits {
                    return Err(EnsureError::Failed(limited::BEGAN_BEFORE.into()));
                }
                let holds = match sub_agents {
                    0 => Holds::Answer,
                    count => Holds::SubAgents(count),
                };
                let (folder, account) = (start.folder.as_deref(), start.account.as_deref());
                self.tell_held(id, moving, folder, account, holds).await;
                return Ok(false);
            }
        }
        self.still_wanted(id, &start)?;
        if delegated && let Some(why) = delegated::folder_refusal(&cwd) {
            return Err(EnsureError::Failed(why));
        }
        let state = target.claude_state();
        let settings = target.config_dir.join("settings.json");
        let checked = {
            let folder = cwd.clone();
            let account = state.clone();
            let settings = settings.clone();
            tokio::task::spawn_blocking(move || servers::scan(&folder, &account, &settings))
                .await
                .map_err(|_| {
                    EnsureError::Failed(
                        "could not check the project's MCP servers. Try again.".into(),
                    )
                })?
                .map_err(EnsureError::Failed)?
        };
        self.still_wanted(id, &start)?;
        let files = &checked.files;
        if skipping && let Some(why) = skip::stream_refusal(&target, &cwd, files) {
            return Err(EnsureError::Refused(why));
        }

        let (commands, account_before) = self
            .with(id, |s| {
                (s.background.live_labels(), s.in_use.account.clone())
            })
            .unwrap_or_default();
        self.end_link(id).await;
        self.give_up_steers(id, "Claude Code starts again").await;
        self.with(id, |s| {
            s.open_calls.clear();
            s.given.clear();
        });
        self.still_wanted(id, &start)?;
        if moving {
            let from = self.config.on(old_folder.as_deref());
            self.move_ended(id, &from, start.folder.as_deref(), None)
                .await
                .map_err(EnsureError::Failed)?;
        }

        let first = session.is_none();
        let session = match session.filter(|_| self.jsonl_path(id).is_some()) {
            Some(session) => Session::Resume(session),
            None => Session::New(uuid::Uuid::new_v4().to_string()),
        };
        // Its hooks and requests name the session before the start is through.
        self.with(id, |s| match &session {
            Session::Resume(_) => {}
            Session::New(session) => {
                s.claude_session_id = Some(session.clone());
                s.offset = 0;
                s.partial.clear();
                s.tail_bytes = None;
            }
        });
        let off = &checked.off;
        // What `iii call` in its shell sends with each call.
        let defaults = self.stream_defaults(id, &target, &cwd, files);
        let (defaults, ended) = self.watching_stop(id, start.asking, defaults).await;
        if ended {
            return Err(EnsureError::Stopped);
        }
        let auto_compact = start
            .want
            .auto_compact
            .or(launch.as_ref().and_then(|l| l.auto_compact));
        self.write_settings_from(id, None, &defaults, auto_compact, Some(&checked))
            .map_err(|error| EnsureError::Failed(format!("the harness could not write the conversation's Claude Code settings ({error:#})")))?;
        let mode = || delegated::mode_from(&target, &cwd, |path| files.get(path));
        let permission = self.permission_flags_for(id, skipping, mode);
        // An automatic continuation must never inherit a bypass from the
        // worker's arguments or from the project's settings.
        if self.continuing(id, start.asking)
            && !asks
            && (skip::in_flags(&permission)
                || permission.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "bypassPermissions"
                            | "--permission-mode=bypassPermissions"
                            | "--allow-dangerously-skip-permissions"
                    )
                })
                || mode().as_deref() == Some("bypassPermissions"))
        {
            return Err(EnsureError::Failed(
                "Claude Code cannot continue automatically with permission prompts skipped.".into(),
            ));
        }
        let flags = self.launch_flags(
            id,
            &target,
            &cwd,
            model.as_deref(),
            effort.as_deref(),
            permission,
        );
        let skips = skip::in_flags(&flags);
        let program = Program {
            claude: target.claude_bin.clone(),
            env: clean_env(&target),
            folder: cwd,
            state,
            options: Options {
                session,
                flags: self.with_mode(flags, || self.restart_mode_from(id, |path| files.get(path))),
            },
            limit: READY,
        };
        let launched_at = SystemTime::now();
        let (running, stopped) = self
            .watching_stop(
                id,
                start.asking,
                process::start_checked(&program, &checked, settings),
            )
            .await;
        if stopped {
            // What started is dropped, and ends with that.
            return Err(EnsureError::Stopped);
        }
        let running = running.map_err(|error| {
            self.not_started(id, error, skipping, skips, || {
                crate::cli::folder::found_in(&program.folder, |path| files.get(path))
            })
        })?;

        let mut launch = Launch {
            version: LAUNCH_VERSION,
            hooks: self.hooks_on.load(Ordering::SeqCst),
            stream: self.stream_on.load(Ordering::SeqCst),
            model: model.clone(),
            effort: effort.clone(),
            config_dir: start.folder.clone(),
            skip_permissions: Some(skips),
            skip_seen: None,
            mode_reset: false,
            waits_ms: None,
            own_settings: true,
            limited: limits,
            auto_compact,
            engine_url: self.config.engine_url.clone(),
        };
        // No daemon has these options: a background session gets every flag.
        launch.forget();
        let kept = self.with(id, |s| {
            s.started = true;
            s.launch = Some(launch);
            s.restart_held_told = false;
            s.move_held_told = None;
        });
        if kept.is_none() {
            // Deleted meanwhile: it ends as it is dropped.
            return Err(EnsureError::Failed("conversation gone".into()));
        }
        if !self.listen(id, running) {
            return Err(EnsureError::Failed(STOPS.into()));
        }
        // On disk before it works: a worker that is killed leaves it.
        if let Err(error) = self.save_now().await {
            tracing::warn!(session = %id, %error, "the conversation's Claude Code could not be saved");
        }
        self.now_runs_on(id, start.folder.as_deref(), start.account.as_deref())
            .await;
        self.end_children_stopped_before(id, launched_at, "Claude Code started again")
            .await;
        tracing::info!(session = %id, ?model, ?effort, skips, servers_off = off.len(), "Claude Code runs over the stream");
        // Noted only now, so that a trust card in between loses no notice. Until
        // here only the settings file has the list: nobody may write that file
        // from the conversation while Claude Code starts.
        let said = self.with(id, |s| std::mem::replace(&mut s.servers_off, off.clone()));
        if !off.is_empty() && said.as_ref() != Some(off) {
            self.notice(id, &servers::left_out(off)).await;
        }
        let ended = Ended {
            commands: if open.is_some() { commands } else { Vec::new() },
            ..Default::default()
        };
        self.tell_restarted(id, &start, moving && !first, account_before, ended)
            .await;
        Ok(true)
    }

    /// What goes to Claude Code for the message `said`, `prompt` as text: a skill it has
    /// itself goes as its command. Not from an agent's sub-agent, whose message
    /// starts no command, nor in a conversation with limits: as a command it
    /// brings its own `allowed-tools`.
    pub(crate) async fn content_for(
        self: &Arc<Self>,
        id: &str,
        open: &Open,
        said: &MessageText,
        prompt: String,
    ) -> Value {
        let place = self.with(id, |s| (s.delegated || s.limited, PathBuf::from(&s.cwd)));
        let Some((false, cwd)) = place else {
            return prompt.into();
        };
        let pictures = self.pictures(id, &said.files).await;
        if open.skills.is_empty() || !brings_one(&said.texts) {
            return super::pictures::with_text(pictures, prompt, None);
        }
        let places = Places {
            account: self.claude_config(id).config_dir,
            project: cwd.join(".claude"),
        };
        let skills = open.skills.clone();
        let (texts, attached) = (said.texts.clone(), said.attached.clone());
        let blocks = move || content(&texts, &attached, &skills, &places);
        let blocks = tokio::task::spawn_blocking(blocks).await.ok().flatten();
        super::pictures::with_text(pictures, prompt, blocks)
    }

    /// Follows `running` for the conversation. False when the worker stops: it
    /// ends as it is dropped.
    fn listen(self: &Arc<Self>, id: &str, mut running: Running) -> bool {
        let events = running.events.take();
        let open = Arc::new(Open::new(running, self.links.said.clone()));
        if !self.links.set(id, open.clone()) {
            return false;
        }
        let mark = open.pid().and_then(super::left::Mark::now);
        self.with(id, |s| s.process = mark);
        if let Some(mode) = open.mode() {
            self.tell_mode(id, &mode);
        }
        if let Some(events) = events {
            tokio::spawn(self.clone().follow_link(id.to_string(), open, events));
        }
        true
    }

    fn still_wanted(&self, id: &str, start: &Start<'_>) -> Result<(), EnsureError> {
        match start.restart {
            Some(restart) => self.restart_still_wanted(id, restart),
            None => self.launch_still_wanted(id, start.owner, start.asking),
        }
    }

    /// `flags` with the mode a background session of the conversation would
    /// start in, unless they say one, or a settings file asks for bypass: how
    /// far that one counts is Claude Code's to say.
    pub(crate) fn with_mode(
        &self,
        mut flags: Vec<String>,
        mode: impl FnOnce() -> Option<String>,
    ) -> Vec<String> {
        let named = flags
            .iter()
            .any(|flag| flag == MODE || flag.starts_with("--permission-mode="));
        if !named
            && !skip::in_flags(&flags)
            && let Some(mode) = mode()
        {
            flags.extend([MODE.to_string(), mode]);
        }
        flags
    }

    fn not_started(
        &self,
        id: &str,
        error: NotStarted,
        skipping: bool,
        skips: bool,
        found: impl FnOnce() -> Vec<Value>,
    ) -> EnsureError {
        let why = match error {
            // The worker looked itself: Claude Code said nothing of it.
            NotStarted::NotTrusted => return EnsureError::NotTrusted(String::new(), Some(found())),
            NotStarted::NoHandshake(_, printed) if skips && skip::refused_text(&printed) => {
                return skip::refusal_error(&printed, skipping, &self.config.claude_args);
            }
            NotStarted::NoHandshake(kind, printed) => {
                tracing::warn!(session = %id, kind, bytes = printed.len(), "Claude Code did not get ready");
                let what = match kind {
                    "gone" => "it ended before it was ready",
                    "silent" => "it was not ready in time",
                    _ => "it refused to start",
                };
                format!("{what}; run `claude` in this folder to see why")
            }
            NotStarted::SetupChanged => "The project's setup changed while Claude Code was starting. Send the message again.".into(),
            NotStarted::NoProgram(error) => format!("the program could not be run ({error})"),
            NotStarted::InBackground => {
                "the conversation is still open as a background session of Claude Code".into()
            }
            NotStarted::NoSession => "Claude Code no longer has the conversation".into(),
        };
        EnsureError::Failed(why)
    }

    /// Says what the person would miss after a start: another account, or what
    /// ended with the old Claude Code. That it started again is no news.
    async fn tell_restarted(
        self: &Arc<Self>,
        id: &str,
        start: &Start<'_>,
        moving: bool,
        account_before: Option<String>,
        ended: Ended,
    ) {
        let what_ended = ended_words(&ended).map(|what| format!("Ended with the restart: {what}."));
        let line = if let Some(label) = &start.label {
            let wake = self.with(id, |s| s.turn.as_ref().is_some_and(|t| t.wake)) == Some(true);
            let words = match wake {
                true => accounts::going_on_again(label, moving),
                false => accounts::running_again(label, moving),
            };
            Some(
                [Some(words), what_ended]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        } else if moving && let Some(to) = self.moved_label(id, account_before.as_deref()).await {
            Some(moved(&to, &ended))
        } else {
            what_ended
        };
        if let Some(line) = line {
            self.notice(id, &line).await;
        }
    }
}
