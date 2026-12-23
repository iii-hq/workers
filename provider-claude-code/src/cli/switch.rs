//! "Switch now" (harness-hub D393) and the stop half of a switch of the
//! global account that waits (D394): `claude-code::accounts::switch-now`
//! and `claude-code::accounts::stop-holders`, which the harness's
//! `harness::accounts` facade calls.
//!
//! A conversation moves to its chosen account when a message finds its
//! Claude Code idle (`turns.rs`, `ensure_claude_for`); what holds the move
//! is its answer, its sub-agents, and a permission or a dialog (D392).
//! "Switch now" stops them instead of waiting:
//!
//! 1. The target account is checked first (D403): tmux lists it, it is
//!    signed in, and no switch of the global account or sign-in of it is
//!    under way. Nothing stops before that.
//! 2. Under the conversation's launch lock, what can be seen to fail is
//!    checked again before anything stops: the account, and that Claude
//!    Code's daemon answers and lists the session. Then, in this order (measured on
//!    Claude Code 2.1.348 and 2.1.353, D404): the answer under way, as the
//!    person's Stop ends it (Escape; a permission prompt or a dialog it
//!    waits on goes with it); then the background sub-agents, with Claude
//!    Code's own stop of them (ctrl+x ctrl+k, twice), which leaves their
//!    end in the transcript. Stopped only by `claude stop`, Claude Code
//!    would start them again by itself at the resume, on the new account,
//!    from their saved transcripts. Then Claude Code itself (`claude stop`);
//!    its background commands and monitors end with it, and at the resume
//!    Claude Code tells the model which did not finish.
//! 3. Claude Code starts on the target account, idle, as a turn would start
//!    it (`ensure_claude_for`): moved to the account's folder, its notice
//!    says what ended (D391), and the conversation's metadata says the
//!    account it runs on now (D390).
//!
//! A start that fails leaves Claude Code stopped, the conversation on the
//! target account: the person's next message starts it there, and the
//! answer says so (`failed`, D405). One that fails because the account was
//! signed out meanwhile leaves the conversation on the account it ran on
//! (`not_signed_in`). A worker that restarts between the stop and the start
//! finishes the start at its own start (`switch_to`).

use iii_sdk::Error;
use serde_json::{Value, json};
use std::sync::Arc;

use crate::accounts::{AccountError, GLOBAL};
use crate::cli::accounts::SessAccount;
use crate::cli::in_use::Ended;
use crate::cli::sess::Want;
use crate::cli::surface::{
    StopHoldersAnswer, StopHoldersRequest, Stopped, StoppedIn, SwitchNowAnswer, SwitchNowRequest,
};
use crate::cli::turns::Owner;
use crate::cli::util::{now_ms, sleep_ms};
use crate::cli::worker::Worker;

/// Claude Code's key for its stop of background agents (`chat:killAgents`,
/// ctrl+x ctrl+k); pressed twice, the first asks to confirm.
pub const STOP_AGENTS_KEYS: &[u8] = b"\x18\x0b";

/// How long the answer under way may take to end after Escape before it is
/// ended as stopped all the same (the Stop's own grace, and a little more).
const ANSWER_END_MS: u64 = if cfg!(test) { 2_000 } else { 10_000 };

/// How long the sub-agents may take to say they stopped.
const AGENTS_END_MS: u64 = if cfg!(test) { 2_000 } else { 8_000 };

/// How long after a stop what Claude Code writes of it opens no turn.
const SWITCHING_TAIL_MS: u64 = if cfg!(test) { 500 } else { 3_000 };

/// How long after a stop what Claude Code says of a task it ended (a
/// sub-agent, a command) is the stop's own, when its end is not told
/// before (`turns.rs`, `stop_caused`).
pub const STOP_TASKS_MS: u64 = if cfg!(test) { 5_000 } else { 30_000 };

/// How long a "Switch now" whose start a message's turn took over waits to
/// see Claude Code running on the account.
const BY_TURN_MS: u64 = if cfg!(test) { 3_000 } else { 30_000 };

/// The pause between the two presses of [`STOP_AGENTS_KEYS`].
const AGENTS_PRESS_GAP_MS: u64 = if cfg!(test) { 100 } else { 700 };

/// Why "Switch now" did not move the conversation (D393's codes).
#[derive(Debug, Clone, PartialEq)]
pub enum SwitchError {
    NotSupported(String),
    UnknownTarget(String),
    NotSignedIn(String),
    Busy(String),
    Failed { message: String, retry: bool },
}

impl SwitchError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotSupported(_) => "not_supported",
            Self::UnknownTarget(_) => "unknown_target",
            Self::NotSignedIn(_) => "not_signed_in",
            Self::Busy(_) => "busy",
            Self::Failed { .. } => "failed",
        }
    }

    /// One JSON object `{ code, message, retry? }`, as the harness reads an
    /// owner's refusal (contract §1.2).
    pub fn into_error(self) -> Error {
        let code = self.code();
        let (message, retry) = match self {
            Self::NotSupported(m) | Self::UnknownTarget(m) | Self::NotSignedIn(m) => (m, false),
            Self::Busy(m) => (m, true),
            Self::Failed { message, retry } => (message, retry),
        };
        let mut object = json!({ "code": code, "message": message });
        if retry {
            object["retry"] = json!(true);
        }
        Error::Handler(object.to_string())
    }
}

/// How long a switch waits for a launch of the conversation: as long as one
/// waits for Claude Code's prompt, with no card in its way.
const LAUNCH_WAIT: std::time::Duration =
    std::time::Duration::from_secs(if cfg!(test) { 2 } else { 60 });

/// The account a target names in the metadata: its id, or `global`.
fn target_key(account: &SessAccount) -> String {
    if account.pinned() {
        account.id.clone()
    } else {
        GLOBAL.to_string()
    }
}

impl Worker {
    /// `claude-code::accounts::switch-now` (D393).
    pub async fn switch_now(self: &Arc<Self>, req: SwitchNowRequest) -> Result<Value, SwitchError> {
        let id = req.session_id.clone();
        let known = self.with(&id, |s| {
            (
                s.switch.clone(),
                req.account.clone().or_else(|| s.account.clone()),
            )
        });
        let target = match &known {
            Some((_, target)) => target.clone(),
            None => req.account.clone(),
        };
        let Some(target) = target else {
            return Err(SwitchError::Failed {
                message: "No account was named for this conversation, and it ran on none here yet."
                    .into(),
                retry: false,
            });
        };
        // 1. The target first: nothing stops for an account it could not
        // run on.
        let place = self.switch_target(&target).await?;
        let Some((lock, _)) = known else {
            // This worker never ran it: nothing runs, nothing to move. Its
            // first message starts it on its account.
            let (_, to) = self.target_place(&place).await;
            return Ok(answer("unchanged", to, Stopped::default()));
        };
        let key = target_key(&target);
        let done_before = self.switches_done(&id);
        let _one = lock.lock().await;
        // Another "Switch now" to the same account ended while this one
        // waited: the same move.
        if let Some(done) = self
            .with(&id, |s| {
                s.last_switch
                    .as_ref()
                    .filter(|(to, n, _)| *to == key && *n > done_before)
                    .map(|(_, _, answer)| answer.clone())
            })
            .flatten()
        {
            return Ok(done);
        }
        // Checked again under the lock: the account may have changed while
        // this one waited (signed out, a sign-in under way, another place).
        let place = self.switch_target(&target).await?;
        let (wanted, to) = self.target_place(&place).await;
        let result = self
            .switch_locked(&id, &target, wanted.as_deref(), to, &place.label)
            .await;
        if let Ok(answer) = &result {
            let n = done_before.max(self.switches_done(&id)) + 1;
            self.with(&id, |s| s.last_switch = Some((key, n, answer.clone())));
        }
        result
    }

    /// The folder Claude Code runs in on `place` (`None`: the slot) and the
    /// account in use it names there.
    async fn target_place(
        &self,
        place: &crate::accounts::SignInPlace,
    ) -> (Option<std::path::PathBuf>, Option<String>) {
        let wanted = crate::cli::folder::sign_in_folder(&place.home);
        let to = self
            .in_use_at(
                wanted.as_deref(),
                wanted.as_ref().map(|_| place.account.as_str()),
            )
            .await;
        (wanted, to)
    }

    /// How many "Switch now" of the conversation `id` ended with an answer.
    fn switches_done(&self, id: &str) -> u64 {
        self.with(id, |s| s.last_switch.as_ref().map(|(_, n, _)| *n))
            .flatten()
            .unwrap_or(0)
    }

    /// Where `target` runs, as tmux says now, when "Switch now" may move
    /// to it.
    async fn switch_target(
        &self,
        target: &SessAccount,
    ) -> Result<crate::accounts::SignInPlace, SwitchError> {
        let asked = target.pinned().then_some(target.id.as_str());
        let place = match tokio::time::timeout(
            crate::cli::accounts::SIGNED_IN_CHECK * 2,
            self.accounts.sign_in(asked),
        )
        .await
        {
            Err(_) => {
                return Err(SwitchError::Failed {
                    message: "tmux did not say in time where the account's sign-in is; nothing was stopped.".into(),
                    retry: true,
                });
            }
            Ok(Err(AccountError::UnknownAccount(id))) => {
                return Err(SwitchError::UnknownTarget(format!(
                    "There is no Claude Code account \"{id}\"; nothing was stopped."
                )));
            }
            Ok(Err(AccountError::NotSignedIn(_))) => {
                return Err(SwitchError::NotSignedIn(
                    "No Claude Code account is signed in as the default one; nothing was stopped."
                        .into(),
                ));
            }
            Ok(Err(AccountError::Busy(id))) => {
                return Err(SwitchError::Busy(format!(
                    "The Claude Code account \"{id}\" is renewing its sign-in; nothing was stopped. Try again in a moment."
                )));
            }
            Ok(Err(error)) => {
                return Err(SwitchError::Failed {
                    message: format!("{} Nothing was stopped.", error.message()),
                    retry: true,
                });
            }
            Ok(Ok(place)) => place,
        };
        if !place.signed_in {
            return Err(SwitchError::NotSignedIn(format!(
                "{} is signed out: sign it in first. Nothing was stopped.",
                place.label
            )));
        }
        if place.settling {
            return Err(SwitchError::Busy(format!(
                "A switch of the default account or a sign-in of {} is under way; nothing was stopped. Try again once it is done.",
                place.label
            )));
        }
        Ok(place)
    }

    /// Steps 2 and 3, under the conversation's "Switch now" lock.
    async fn switch_locked(
        self: &Arc<Self>,
        id: &str,
        target: &SessAccount,
        wanted: Option<&std::path::Path>,
        to: Option<String>,
        label: &str,
    ) -> Result<Value, SwitchError> {
        let Some((folder, bg, launch, in_use, ran)) = self.with(id, |s| {
            (
                s.config_dir.clone(),
                s.bg.clone(),
                s.launch.clone(),
                s.in_use.account.clone(),
                s.claude_session_id.is_some(),
            )
        }) else {
            return Ok(answer("unchanged", to, Stopped::default()));
        };
        // Claude Code never ran for it: its first message starts it on the
        // account.
        if !ran {
            self.with(id, |s| s.account = Some(target.clone()));
            return Ok(answer("unchanged", to, Stopped::default()));
        }
        let config = self.config.on(folder.as_deref());
        // Already where the target runs (its folder, or the slot), and
        // Claude Code runs there: nothing moves, and a move told as waiting
        // is off. Stopped there (a start that failed after its folder
        // moved), it starts there, idle, below.
        if folder.as_deref() == wanted
            && let Some(bg) = &bg
            && matches!(crate::cli::bg::find(&config, bg).await, Ok(Some(_)))
        {
            self.with(id, |s| s.account = Some(target.clone()));
            self.tell_move_dropped(id).await;
            return Ok(answer("unchanged", in_use.or(to), Stopped::default()));
        }
        let Some(launching) = self.with(id, |s| s.launching.clone()) else {
            return Ok(answer("unchanged", to, Stopped::default()));
        };
        self.with(id, |s| s.switching += 1);
        let stop = self
            .stop_for_switch(id, target, bg.as_deref(), &config, &launching, label)
            .await;
        let (stopped, ended, before) = match stop {
            Ok(done) => done,
            Err(error) => {
                self.end_switching_soon(id);
                return Err(error);
            }
        };
        // 3. Claude Code on the target, idle.
        let what = crate::cli::in_use::ended_words(&ended)
            .map(|what| format!(" Stopped: {what}."))
            .unwrap_or_default();
        self.with(id, |s| s.switch_ended = Some(ended));
        let started = match self.start_idle(id, launch.as_ref()).await {
            Ok(Start::Started) => Ok(()),
            // A message's turn starts it instead: a move once it runs there.
            Ok(Start::ByTurn) => self.started_by_turn(id, wanted, &launching).await,
            Err(reason) => Err(StartFailed::Reason(reason)),
        };
        self.with(id, |s| {
            s.switch_to = None;
            s.switch_ended = None;
        });
        self.save_state();
        self.end_switching_soon(id);
        match started {
            // Moved only when Claude Code runs where the account is now:
            // the start keeps a Claude Code that is still at work where it
            // was (its stop did not take), and the move waits for it.
            Ok(()) => {
                let (now_in, in_use) = self
                    .with(id, |s| (s.config_dir.clone(), s.in_use.account.clone()))
                    .unwrap_or_default();
                if now_in.as_deref() != wanted {
                    let from = match &in_use {
                        Some(from) => self.account_label(from).await,
                        None => None,
                    };
                    tracing::warn!(session = %id, "Switch now: Claude Code still runs where it was, at work; the move waits for it");
                    return Err(SwitchError::Busy(format!(
                        "Claude Code is still at work{}, so the conversation moves to {label} when it is done. Try again in a moment.",
                        from.map(|from| format!(" on {from}")).unwrap_or_default()
                    )));
                }
                let account = in_use.or(to);
                tracing::info!(session = %id, account = account.as_deref().unwrap_or("-"), "Switch now: Claude Code runs on the account");
                Ok(answer("moved", account, stopped))
            }
            Err(StartFailed::Busy(message)) => Err(SwitchError::Busy(format!("{message}{what}"))),
            Err(StartFailed::Reason(reason)) => {
                // Signed out after the checks: it did not move. The
                // conversation is on the account it ran on, and its next
                // message starts Claude Code there (moving its folder back
                // under the launch lock first, if it moved already).
                if let Err(SwitchError::NotSignedIn(_) | SwitchError::UnknownTarget(_)) =
                    self.switch_target(target).await
                {
                    tracing::warn!(session = %id, %reason, "Switch now: the account was signed out before Claude Code started there");
                    self.with(id, |s| {
                        if s.account.as_ref() == Some(target) {
                            s.account = before;
                        }
                    });
                    self.save_state();
                    return Err(SwitchError::NotSignedIn(format!(
                        "{label} was signed out before Claude Code started there. Claude Code is stopped, and the conversation stays on its account: your next message starts Claude Code there again.{what}"
                    )));
                }
                tracing::warn!(session = %id, %reason, "Switch now: Claude Code did not start on the account");
                Err(SwitchError::Failed {
                    message: format!(
                        "Claude Code stopped, but did not start on {label} ({reason}). The conversation is on {label} now: your next message starts it there.{what}"
                    ),
                    retry: false,
                })
            }
        }
    }

    /// The launch lock of the conversation, once no launch holds it: None at
    /// `until`, or at once while one waits behind a card, as long as the
    /// person takes to answer it.
    async fn launch_over<'a>(
        &self,
        id: &str,
        launching: &'a tokio::sync::Mutex<()>,
        until: tokio::time::Instant,
    ) -> Option<tokio::sync::MutexGuard<'a, ()>> {
        const LOOK: std::time::Duration = std::time::Duration::from_millis(250);
        loop {
            if let Ok(free) = tokio::time::timeout(LOOK, launching.lock()).await {
                return Some(free);
            }
            let behind_card = self.with(id, |s| s.ready_wait && s.term_card.is_some());
            if behind_card == Some(true) || tokio::time::Instant::now() >= until {
                return None;
            }
        }
    }

    /// Step 2, under the launch lock: no turn types into Claude Code
    /// meanwhile (one that comes waits, then starts it on the target).
    /// What can be seen to fail is checked before anything stops (D403):
    /// the account's sign-in again, and that Claude Code's daemon answers
    /// and lists the session. Then what holds the move, then Claude Code.
    /// Answers what it stopped, what ended, and the account the
    /// conversation named before; on an error the conversation stays on it.
    async fn stop_for_switch(
        self: &Arc<Self>,
        id: &str,
        target: &SessAccount,
        bg: Option<&str>,
        config: &crate::cli::config::Config,
        launching: &tokio::sync::Mutex<()>,
        label: &str,
    ) -> Result<(Stopped, Ended, Option<SessAccount>), SwitchError> {
        // A launch may keep it for as long as a card waits for the person.
        let until = tokio::time::Instant::now() + LAUNCH_WAIT;
        let Some(_launching) = self.launch_over(id, launching, until).await else {
            return Err(SwitchError::Busy(
                "Claude Code is starting, or waits for an answer in the conversation; nothing was stopped. Answer it or stop the turn, then try again.".into(),
            ));
        };
        self.switch_target(target).await?;
        let running = match bg {
            Some(bg) => match crate::cli::bg::find_strict(config, bg).await {
                Ok(row) => row.is_some(),
                Err(error) => {
                    return Err(SwitchError::Failed {
                        message: format!(
                            "Claude Code's service could not say whether the conversation runs ({error:#}); nothing was stopped."
                        ),
                        retry: true,
                    });
                }
            },
            None => false,
        };
        let before = self.with(id, |s| s.account.clone()).flatten();
        self.with(id, |s| {
            s.account = Some(target.clone());
            s.switch_to = Some(target.clone());
        });
        let back = |me: &Arc<Self>| {
            me.with(id, |s| {
                s.account = before.clone();
                s.switch_to = None;
            });
            me.save_state();
        };
        let mut stopped = Stopped::default();
        let Some(bg) = bg.filter(|_| running) else {
            self.save_state();
            return Ok((stopped, Ended::default(), before));
        };
        // On disk before anything stops: a worker that restarts after the
        // stop starts Claude Code on the account (`finish_switches`).
        if let Err(error) = self.save_now().await {
            back(self);
            return Err(SwitchError::Failed {
                message: format!(
                    "The worker could not save the switch ({error}); nothing was stopped."
                ),
                retry: true,
            });
        }
        let held = self.stop_holding(id, bg, true).await;
        stopped.answer = held.answer;
        stopped.sub_agents = held.sub_agents - held.left;
        // Sub-agents that did not say they stopped would start again with
        // Claude Code: it is not stopped, and nothing moves.
        if held.left > 0 {
            tracing::warn!(session = %id, left = held.left, "Switch now: sub-agents did not stop; Claude Code is not stopped");
            // Claude Code goes on, and its background commands with it.
            self.unclaim(id, &held.commands);
            back(self);
            let what = crate::cli::in_use::ended_words(&Ended {
                answer: held.answer,
                sub_agents: stopped.sub_agents as usize,
                commands: Vec::new(),
            });
            return Err(SwitchError::Failed {
                message: format!(
                    "{} of its sub-agents did not stop, so Claude Code was not stopped and the conversation did not move to {label}: it stays on its account. {}",
                    held.left,
                    match what {
                        Some(what) => format!("Stopped: {what}."),
                        None => "Nothing was stopped.".into(),
                    }
                ),
                retry: true,
            });
        }
        let commands = self
            .with(id, |s| s.background.live_labels())
            .unwrap_or_default();
        stopped.commands = commands.len() as u32;
        let ended = Ended {
            answer: held.answer,
            sub_agents: held.sub_agents as usize,
            commands,
        };
        self.set_pane(id, None);
        let stop = crate::cli::bg::stop(config, bg).await;
        if let Err(error) = stop
            && let Err(still) = self.ended_in(config, bg).await
        {
            // It may still run: nothing moves, and what was not stopped
            // keeps running.
            tracing::warn!(session = %id, %error, %still, "Switch now: Claude Code could not be stopped; nothing moves");
            back(self);
            let what = crate::cli::in_use::ended_words(&Ended {
                commands: Vec::new(),
                ..ended
            });
            return Err(SwitchError::Failed {
                message: format!(
                    "Claude Code could not be stopped ({error}), so the conversation did not move to {label}: it stays on its account. {}",
                    match what {
                        Some(what) => format!("Stopped before that: {what}."),
                        None => "Nothing was stopped.".into(),
                    }
                ),
                retry: true,
            });
        }
        tracing::info!(session = %id, answer = stopped.answer, sub_agents = stopped.sub_agents, commands = stopped.commands, "Switch now: Claude Code stopped");
        Ok((stopped, ended, before))
    }

    /// Starts Claude Code for `id` with no message, as it last ran (model,
    /// effort; permission flags as configured now, never a turn's
    /// consent): on the account the conversation names now.
    async fn start_idle(
        self: &Arc<Self>,
        id: &str,
        launch: Option<&crate::cli::sess::Launch>,
    ) -> Result<Start, String> {
        let want = Want {
            model: launch.and_then(|l| l.model.clone()),
            effort: launch.and_then(|l| l.effort.clone()),
            skip_permissions: None,
        };
        match self.ensure_claude_for(id, &want, Owner::Wake, None).await {
            Ok(_) => Ok(Start::Started),
            Err(crate::cli::turns::EnsureError::NotTrusted) => Err(
                "Claude Code does not trust the folder on this account yet; it asks with your next message".into(),
            ),
            // A message's turn came meanwhile: it starts Claude Code itself.
            Err(crate::cli::turns::EnsureError::Stopped) => Ok(Start::ByTurn),
            Err(crate::cli::turns::EnsureError::Failed(reason))
            | Err(crate::cli::turns::EnsureError::Refused(reason)) => Err(reason),
            Err(crate::cli::turns::EnsureError::SignInEnded(failure)) => Err(failure.reason()),
            Err(crate::cli::turns::EnsureError::SignInHeld(held)) => Err(format!("{held:?}")),
        }
    }

    /// After a start a message's turn took over: Claude Code is seen
    /// running in `wanted` once that turn's launch is done (within
    /// [`BY_TURN_MS`]), else the move is not told as done.
    async fn started_by_turn(
        self: &Arc<Self>,
        id: &str,
        wanted: Option<&std::path::Path>,
        launching: &tokio::sync::Mutex<()>,
    ) -> Result<(), StartFailed> {
        let until = now_ms() + BY_TURN_MS;
        loop {
            // The turn's launch, if it runs now.
            let left = until.saturating_sub(now_ms());
            let _ = tokio::time::timeout(std::time::Duration::from_millis(left), launching.lock())
                .await;
            let (dir, bg) = self
                .with(id, |s| (s.config_dir.clone(), s.bg.clone()))
                .unwrap_or_default();
            if dir.as_deref() == wanted
                && let Some(bg) = &bg
                && matches!(
                    crate::cli::bg::find(&self.config.on(wanted), bg).await,
                    Ok(Some(_))
                )
            {
                return Ok(());
            }
            if now_ms() >= until {
                tracing::info!(session = %id, "Switch now: a message's turn took over the start, and Claude Code is not seen running on the account yet");
                return Err(StartFailed::Busy(
                    "A message to the conversation starts Claude Code on the account now; it is not running there yet. Try again in a moment.".into(),
                ));
            }
            sleep_ms(200).await;
        }
    }

    /// Stops what holds a move in the conversation `id`, whose Claude Code
    /// runs as `bg` (D392, D404): its answer under way, then its background
    /// sub-agents. Claude Code goes on running. Called under the launch
    /// lock, or by [`Self::stop_holders`].
    /// What Claude Code does meanwhile opens no Chat turn: the caller sets
    /// `switching` around it.
    /// `ends_commands`: Claude Code is stopped next, and its background
    /// commands end with it (their end is the stop's too).
    async fn stop_holding(self: &Arc<Self>, id: &str, bg: &str, ends_commands: bool) -> Held {
        let mut held = Held::default();
        // Counted before the answer stops: one it ran in the foreground
        // ends with it.
        let agents = self.running_subagents(id);
        // What Claude Code says of these as they stop (their end, their
        // kill) is the stop's own: no wake (`wake`).
        let (agent_ids, command_ids): (Vec<(String, String)>, Vec<String>) = {
            let w = self.world();
            match w.sessions.get(id) {
                Some(s) => (
                    s.children
                        .iter()
                        .filter(|(_, cid)| w.sessions.get(cid).is_some_and(|c| !c.done))
                        .cloned()
                        .collect(),
                    s.background
                        .items
                        .iter()
                        .filter(|i| ends_commands && i.state.is_live())
                        .map(|i| i.id.clone())
                        .collect(),
                ),
                None => Default::default(),
            }
        };
        held.commands = command_ids.clone();
        let ids: Vec<String> = agent_ids
            .iter()
            .map(|(agent, _)| agent.clone())
            .chain(command_ids)
            .collect();
        let until = now_ms() + STOP_TASKS_MS;
        self.with(id, |s| {
            s.stop_tasks.extend(ids.into_iter().map(|t| (t, until)))
        });
        // The answer under way (a permission prompt or a dialog with it), as
        // the person's Stop ends it: Escape in its terminal.
        if let Some(turn_id) = self.with(id, |s| s.turn_id()).flatten() {
            held.answer = true;
            match self.attach(id, bg).await {
                // Escape goes into it next: what Claude Code writes now is
                // the stop's.
                Ok(_) => self.with(id, |s| s.stop_output = true).unwrap_or(()),
                Err(error) => {
                    tracing::warn!(session = %id, %error, "Claude Code's terminal could not be opened to stop its answer");
                }
            }
            self.on_cancel(json!({ "session_id": id, "turn_id": turn_id }))
                .await;
            let until = now_ms() + ANSWER_END_MS;
            while now_ms() < until && self.turn_is(id, &turn_id) {
                sleep_ms(100).await;
            }
            if self.turn_is(id, &turn_id) {
                self.end_turn_of(id, Some(&turn_id), "cancelled", json!({}), false)
                    .await;
            }
        }
        // Its background sub-agents, with Claude Code's own stop, which
        // writes their end (a stop of Claude Code alone would have them
        // start again at the resume).
        held.sub_agents = agents as u32;
        if self.running_subagents(id) > 0 {
            match self.attach(id, bg).await {
                Ok(pane) => {
                    // The keys go into it next: what Claude Code writes now
                    // is the stop's.
                    self.with(id, |s| s.stop_output = true);
                    for press in 0..2 {
                        if press > 0 {
                            sleep_ms(AGENTS_PRESS_GAP_MS).await;
                        }
                        if let Err(error) = pane.write(STOP_AGENTS_KEYS) {
                            tracing::warn!(session = %id, %error, "the keys that stop Claude Code's sub-agents could not be typed");
                        }
                    }
                    let until = now_ms() + AGENTS_END_MS;
                    while now_ms() < until && self.running_subagents(id) > 0 {
                        sleep_ms(100).await;
                    }
                    // Claude Code tells its model at once, in a turn of its
                    // own: stopped too, as the move is what comes next.
                    sleep_ms(AGENTS_PRESS_GAP_MS).await;
                    let _ = pane.escape();
                }
                Err(error) => {
                    tracing::warn!(session = %id, %error, "Claude Code's terminal could not be opened to stop its sub-agents");
                }
            }
            let left = self.running_subagents(id);
            if left > 0 {
                tracing::warn!(session = %id, left, "sub-agents did not say they stopped");
            }
            held.left = (left as u32).min(held.sub_agents);
            // Those still running go on: their later end is their own.
            if left > 0 {
                let going_on: Vec<String> = {
                    let w = self.world();
                    agent_ids
                        .iter()
                        .filter(|(_, cid)| w.sessions.get(cid).is_some_and(|c| !c.done))
                        .map(|(agent, _)| agent.clone())
                        .collect()
                };
                self.unclaim(id, &going_on);
            }
        }
        held
    }

    /// Takes `tasks` out of the conversation `id`'s [`crate::cli::sess::Sess::stop_tasks`]:
    /// a stop that did not happen, so their end opens its Chat turn.
    fn unclaim(&self, id: &str, tasks: &[String]) {
        self.with(id, |s| {
            for task in tasks {
                s.stop_tasks.remove(task);
            }
        });
    }

    /// What Claude Code writes of a stop a moment after it (the end of its
    /// sub-agents, a resume's notes) opens no Chat turn either: `switching`
    /// ends a little later.
    /// The wakes that came meanwhile (not what the stop caused) open one
    /// turn then, with every reason. The tasks it stopped stay its own
    /// until their end is told ([`STOP_TASKS_MS`]).
    fn end_switching_soon(self: &Arc<Self>, id: &str) {
        let (me, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            sleep_ms(SWITCHING_TAIL_MS).await;
            let kept = me
                .with(&id, |s| {
                    s.switching = s.switching.saturating_sub(1);
                    if s.switching > 0 {
                        return Vec::new();
                    }
                    s.stop_output = false;
                    std::mem::take(&mut s.wake_after_switch)
                })
                .unwrap_or_default();
            if !kept.is_empty() {
                let reason = kept.join(" ");
                tracing::info!(session = %id, %reason, "the wakes that came during a Switch now open their turn now");
                me.wake(&id, &reason).await;
            }
        });
    }

    /// `claude-code::accounts::stop-holders` (D394): for each of this
    /// worker's conversations whose Claude Code runs in `account`'s folder,
    /// what holds a switch of the global account to it. Their Claude Code
    /// keeps running, and moves with its next message.
    pub async fn stop_holders(
        self: &Arc<Self>,
        req: StopHoldersRequest,
    ) -> Result<Value, SwitchError> {
        let home = match self.accounts.home(req.account.trim()).await {
            Ok(home) => home,
            Err(AccountError::UnknownAccount(id)) => {
                return Err(SwitchError::UnknownTarget(format!(
                    "There is no Claude Code account \"{id}\"."
                )));
            }
            // Signed out, or tmux away: no folder to look in.
            Err(error) => {
                return Err(SwitchError::Failed {
                    message: error.message(),
                    retry: true,
                });
            }
        };
        let Some(dir) = crate::cli::folder::sign_in_folder(&home) else {
            // Global already: nothing on its folder holds a switch to it.
            return Ok(serde_json::to_value(StopHoldersAnswer {
                conversations: Vec::new(),
            })
            .unwrap_or_default());
        };
        // Only the conversations the person was shown as holding the
        // switch: one that went to work after that is not stopped.
        let named: std::collections::HashSet<&str> =
            req.conversations.iter().map(String::as_str).collect();
        let on_it: Vec<(String, String)> = {
            let w = self.world();
            w.sessions
                .values()
                .filter(|s| s.parent.is_none() && named.contains(s.session_id.as_str()))
                .filter(|s| {
                    s.config_dir
                        .as_deref()
                        .is_some_and(|d| crate::accounts::same_folder(d, &dir))
                })
                .filter_map(|s| s.bg.clone().map(|b| (s.session_id.clone(), b)))
                .collect()
        };
        let mut conversations = Vec::new();
        // One wait for all of them: the harness gives the whole 80 s.
        let until = tokio::time::Instant::now() + LAUNCH_WAIT;
        for (id, _) in on_it {
            // A "Switch now" of the conversation first: one at a time, and
            // it may move the conversation elsewhere meanwhile.
            let Some(lock) = self.with(&id, |s| s.switch.clone()) else {
                continue;
            };
            let _one = lock.lock().await;
            let Some(bg) = self
                .with(&id, |s| {
                    s.config_dir
                        .as_deref()
                        .is_some_and(|d| crate::accounts::same_folder(d, &dir))
                        .then(|| s.bg.clone())
                        .flatten()
                })
                .flatten()
            else {
                continue;
            };
            let config = self.claude_config(&id);
            if !matches!(crate::cli::bg::find(&config, &bg).await, Ok(Some(_))) {
                continue;
            }
            let Some(launching) = self.with(&id, |s| s.launching.clone()) else {
                continue;
            };
            // One that starts, or waits for an answer, holds nothing yet.
            let Some(_launching) = self.launch_over(&id, &launching, until).await else {
                tracing::warn!(session = %id, "a launch under way keeps the conversation; what holds the switch of the default account there was not stopped");
                continue;
            };
            self.with(&id, |s| s.switching += 1);
            let held = self.stop_holding(&id, &bg, false).await;
            self.end_switching_soon(&id);
            // Only what said it stopped: sub-agents still running hold the
            // switch still.
            let sub_agents = held.sub_agents - held.left;
            if held.left > 0 {
                tracing::warn!(session = %id, left = held.left, "sub-agents that hold the switch of the default account did not stop");
            }
            if held.answer || sub_agents > 0 {
                tracing::info!(session = %id, answer = held.answer, sub_agents, "stopped what held the switch of the default account");
                conversations.push(StoppedIn {
                    session_id: id,
                    stopped: Stopped {
                        answer: held.answer,
                        sub_agents,
                        commands: 0,
                    },
                });
            }
        }
        Ok(serde_json::to_value(StopHoldersAnswer { conversations }).unwrap_or_default())
    }

    /// At the worker's start: a "Switch now" the last run stopped Claude
    /// Code for and did not start it again: started now on its account,
    /// idle; one whose Claude Code still runs moves with its next message.
    pub(crate) async fn finish_switches(self: &Arc<Self>) {
        let left: Vec<(String, SessAccount)> = {
            let w = self.world();
            w.sessions
                .values()
                .filter_map(|s| s.switch_to.clone().map(|t| (s.session_id.clone(), t)))
                .collect()
        };
        for (id, target) in left {
            let (bg, launch) = self
                .with(&id, |s| {
                    s.account = Some(target.clone());
                    (s.bg.clone(), s.launch.clone())
                })
                .unwrap_or_default();
            let config = self.claude_config(&id);
            let running = match &bg {
                Some(bg) => !matches!(crate::cli::bg::find(&config, bg).await, Ok(None)),
                None => false,
            };
            if running {
                tracing::info!(session = %id, "a Switch now the last run began left Claude Code running: it moves with the next message");
            } else {
                tracing::info!(session = %id, account = %target.id, "a Switch now the last run began: Claude Code starts on its account");
                let (me, id2, launch) = (self.clone(), id.clone(), launch.clone());
                // The mark stays until the start is over: a worker that
                // restarts meanwhile starts it again.
                tokio::spawn(async move {
                    if let Err(reason) = me.start_idle(&id2, launch.as_ref()).await {
                        tracing::warn!(session = %id2, %reason, "Claude Code did not start on the account a Switch now chose; the next message starts it");
                    }
                    me.with(&id2, |s| s.switch_to = None);
                    me.save_state();
                });
                continue;
            }
            self.with(&id, |s| s.switch_to = None);
        }
        self.save_state();
    }
}

/// What [`Worker::stop_holding`] stopped.
#[derive(Debug, Default, Clone)]
struct Held {
    answer: bool,
    sub_agents: u32,
    /// Of `sub_agents`, those that did not say they stopped (all of them
    /// when the keys could not be typed).
    left: u32,
    /// The background commands taken as ending with this stop (Claude
    /// Code's stop ends them).
    commands: Vec<String>,
}

/// How [`Worker::start_idle`] started Claude Code.
enum Start {
    Started,
    /// A message's turn came meanwhile, and starts it itself.
    ByTurn,
}

/// Why a "Switch now"'s start did not end with Claude Code running on the
/// account.
enum StartFailed {
    Reason(String),
    Busy(String),
}

impl From<String> for StartFailed {
    fn from(reason: String) -> Self {
        Self::Reason(reason)
    }
}

fn answer(state: &str, account: Option<String>, stopped: Stopped) -> Value {
    serde_json::to_value(SwitchNowAnswer {
        state: state.into(),
        account,
        stopped,
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::TmuxAccounts;
    use crate::accounts::testing::FakeEngine;

    // Prevents: a task a switch stopped long ago keeping its end from
    // waking the conversation for good, or one end that Claude Code tells
    // twice taken as the stop's both times.
    #[tokio::test]
    async fn a_stopped_tasks_end_is_the_stops_once_and_only_for_a_while() {
        let root = tempfile::tempdir().unwrap();
        let w = crate::cli::worker::tests_support::worker(root.path());
        w.world()
            .sessions
            .insert("c1".into(), crate::cli::sess::Sess::new("c1", "/w"));
        let note = |task: &str| {
            format!(
                "<task-notification>\n<task-id>{task}</task-id>\n<status>killed</status>\n<summary>Agent \"Look around\" was stopped</summary>\n</task-notification>"
            )
        };
        w.with("c1", |s| {
            s.stop_tasks.insert("a1".into(), now_ms() + STOP_TASKS_MS);
            s.stop_tasks.insert("a2".into(), now_ms().saturating_sub(1));
        });
        assert!(w.stop_caused("c1", &note("a1")));
        assert!(!w.stop_caused("c1", &note("a1")), "told once");
        assert!(!w.stop_caused("c1", &note("a2")), "too late");
        assert!(w.with("c1", |s| s.stop_tasks.is_empty()).unwrap());
    }

    // Prevents: "Switch now" stopping a conversation while tmux moves
    // sign-ins (a switch of the global account waits, or a sign-in of the
    // target is under way): Claude Code would start on a sign-in about to
    // move. It answers busy, retry, and stops nothing: no `claude` runs.
    #[tokio::test]
    async fn switch_now_waits_for_a_switch_or_a_sign_in_under_way() {
        for extra in [
            json!({ "pending_global": { "account": "personal", "by": "person", "waiting_for": [], "at_ms": 1 } }),
            json!({ "logins": [{ "login_id": "l1", "account": "personal", "state": "waiting_code" }] }),
        ] {
            let root = tempfile::tempdir().unwrap();
            let accounts = root.path().join("accounts");
            let engine = FakeEngine::new(move |function_id, _| {
                assert_eq!(function_id, crate::accounts::ACCOUNTS_LIST_FN);
                let mut listing = json!({ "global": "work", "accounts": [
                    { "id": "work", "name": "Work", "dir": accounts.join("work"), "signed_in": true },
                    { "id": "personal", "name": "Personal", "dir": accounts.join("personal"), "signed_in": true },
                ] });
                for (k, v) in extra.as_object().unwrap() {
                    listing[k] = v.clone();
                }
                Ok(listing)
            });
            let config = crate::cli::worker::tests_support::worker(root.path())
                .config
                .clone();
            let w = Worker::with_accounts(
                iii_sdk::IIIClient::new("ws://127.0.0.1:9"),
                config,
                Arc::new(TmuxAccounts::new(engine)),
            );
            let mut s = crate::cli::sess::Sess::new("c1", "/w");
            s.bg = Some("ab12cd34".into());
            s.claude_session_id = Some("u1".into());
            w.world().sessions.insert("c1".into(), s);
            let request: SwitchNowRequest = serde_json::from_value(json!({
                "session_id": "c1", "account": { "id": "personal", "source": "session" },
            }))
            .unwrap();
            let error = w.switch_now(request).await.unwrap_err();
            assert_eq!(error.code(), "busy", "{error:?}");
            assert!(error.into_error().to_string().contains("\"retry\":true"));
            assert!(
                w.with("c1", |s| s.switch_to.is_none() && s.switching == 0)
                    .unwrap()
            );
            assert_eq!(
                w.with("c1", |s| s.account.clone()).flatten(),
                None,
                "the conversation stays where it was"
            );
        }
    }

    // Prevents: "Switch now" waiting without end for a launch that a card
    // holds until the person answers (PR #2556 review).
    #[tokio::test]
    async fn a_launch_held_by_a_card_makes_the_switch_busy() {
        let root = tempfile::tempdir().unwrap();
        let w = crate::cli::worker::tests_support::worker(root.path());
        w.world()
            .sessions
            .insert("c1".into(), crate::cli::sess::Sess::new("c1", "/w"));
        let launching = w.with("c1", |s| s.launching.clone()).unwrap();
        let _held = launching.lock().await;
        let target: SessAccount =
            serde_json::from_value(json!({ "id": "personal", "source": "session" })).unwrap();
        let config = w.config.clone();
        w.with("c1", |s| {
            s.ready_wait = true;
            s.term_card = Some(("cc_q_term_1".into(), "Resume?".into()));
        });
        let since = std::time::Instant::now();
        let stopped = w
            .stop_for_switch("c1", &target, None, &config, &launching, "Personal")
            .await;
        assert!(matches!(stopped, Err(SwitchError::Busy(_))));
        assert!(since.elapsed() < LAUNCH_WAIT, "said at once");
        assert_eq!(w.with("c1", |s| s.account.clone()).flatten(), None);
    }
}
